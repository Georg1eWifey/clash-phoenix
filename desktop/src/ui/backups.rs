mod model;

use std::{path::PathBuf, time::Duration};

use chrono::Utc;
use gpui::{
    App, AppContext as _, Context, Div, Entity, FocusHandle, Focusable as _, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, Styled as _, Subscription, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    ActiveTheme as _, Disableable as _, IconName, Sizable as _,
    button::ButtonVariants as _,
    input::{Input, InputEvent, InputState},
    scroll::ScrollableElement as _,
    switch::Switch,
    tab::{Tab, TabBar},
};

use crate::{
    config::{Config, IVerge},
    feat,
    ui::{
        format,
        kit::{self, AsyncJob, Modal, ModalAction, Tone},
        locale::t,
        style,
    },
};

use self::model::{
    AutoBackupSnapshot, BackupRow, BackupSource, ConfirmAction, MAX_INTERVAL_HOURS, MIN_INTERVAL_HOURS,
    PendingConfirmation, VergeBackupSnapshot, WebDavFieldError, WebDavSnapshot, WebDavStatus, WebDavValidation,
    describe_webdav_failure, pagination_bounds, parse_interval_hours, parse_local_rows, parse_webdav_rows,
    validate_webdav_credentials,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Section {
    Main,
    History,
    WebDav,
}

impl Section {
    pub(super) fn title(self) -> SharedString {
        match self {
            Self::Main => t!("settings.modals.backup.title"),
            Self::History => t!("settings.modals.backup.history.title"),
            Self::WebDav => t!("settings.modals.backup.webdav.title"),
        }
    }
}

pub(crate) struct Backups {
    section: Section,
    opened_from_main: bool,
    auto_confirmed: AutoBackupSnapshot,
    auto_backup: AutoBackupSnapshot,
    auto_job: AsyncJob,
    interval_input: Entity<InputState>,
    interval_dirty: bool,
    pending_interval_sync: Option<String>,

    saved_webdav: WebDavSnapshot,
    saved_webdav_signature: String,
    webdav_url_input: Entity<InputState>,
    webdav_username_input: Entity<InputState>,
    webdav_password_input: Entity<InputState>,
    webdav_accept_invalid_certs: bool,
    webdav_dirty: bool,
    pending_webdav_sync: Option<WebDavSnapshot>,
    webdav_status: WebDavStatus,
    webdav_error: Option<String>,
    webdav_save_job: AsyncJob,
    webdav_backup_job: AsyncJob,
    webdav_list_job: AsyncJob,
    webdav_loaded: bool,
    webdav_rows: Vec<BackupRow>,

    local_create_job: AsyncJob,
    local_import_job: AsyncJob,
    local_move_job: AsyncJob,
    local_list_job: AsyncJob,
    local_exporting: Option<String>,
    local_error: Option<String>,
    local_rows: Vec<BackupRow>,
    /// The local backup folder and whether the user picked it.
    local_folder: Option<(PathBuf, bool)>,

    config_job: AsyncJob,
    history_source: BackupSource,
    history_page: usize,
    pending_confirmation: Option<PendingConfirmation>,
    confirm_focus: FocusHandle,
    confirm_job: AsyncJob,
    restart_job: AsyncJob,

    _subscriptions: Vec<Subscription>,
}

impl Backups {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let auto_defaults = AutoBackupSnapshot::default();
        let interval_input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(auto_defaults.interval_hours.to_string())
                .placeholder("24")
        });
        let webdav_url_input = cx.new(|cx| InputState::new(window, cx).placeholder("https://dav.example.com/path"));
        let webdav_username_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t!("settings.modals.backup.fields.username")));
        let webdav_password_input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(t!("shared.labels.password"))
        });

        let subscriptions = vec![
            cx.subscribe_in(&interval_input, window, Self::on_interval_event),
            cx.subscribe_in(&webdav_url_input, window, Self::on_webdav_input_event),
            cx.subscribe_in(&webdav_username_input, window, Self::on_webdav_input_event),
            cx.subscribe_in(&webdav_password_input, window, Self::on_webdav_input_event),
        ];

        let mut this = Self {
            section: Section::Main,
            opened_from_main: true,
            auto_confirmed: auto_defaults,
            auto_backup: auto_defaults,
            auto_job: AsyncJob::default(),
            interval_input,
            interval_dirty: false,
            pending_interval_sync: None,

            saved_webdav: WebDavSnapshot::default(),
            saved_webdav_signature: String::new(),
            webdav_url_input,
            webdav_username_input,
            webdav_password_input,
            webdav_accept_invalid_certs: false,
            webdav_dirty: false,
            pending_webdav_sync: None,
            webdav_status: WebDavStatus::Unconfigured,
            webdav_error: None,
            webdav_save_job: AsyncJob::default(),
            webdav_backup_job: AsyncJob::default(),
            webdav_list_job: AsyncJob::default(),
            webdav_loaded: false,
            webdav_rows: Vec::new(),

            local_create_job: AsyncJob::default(),
            local_import_job: AsyncJob::default(),
            local_move_job: AsyncJob::default(),
            local_list_job: AsyncJob::default(),
            local_exporting: None,
            local_error: None,
            local_rows: Vec::new(),
            local_folder: None,

            config_job: AsyncJob::default(),
            history_source: BackupSource::Local,
            history_page: 0,
            pending_confirmation: None,
            confirm_focus: cx.focus_handle(),
            confirm_job: AsyncJob::default(),
            restart_job: AsyncJob::default(),

            _subscriptions: subscriptions,
        };
        this.refresh(cx);
        this
    }

    pub(super) fn select(&mut self, section: Section, cx: &mut Context<Self>) {
        self.section = section;
        self.opened_from_main = section == Section::Main;
        if section == Section::History {
            self.history_source = BackupSource::Local;
            self.history_page = 0;
        }
        if !self.confirm_job.busy() {
            self.pending_confirmation = None;
        }
        cx.notify();
    }

    fn show_history(&mut self, source: BackupSource, cx: &mut Context<Self>) {
        self.history_page = 0;
        self.history_source = source;
        self.section = Section::History;
        if source == BackupSource::WebDav
            && !self.webdav_loaded
            && !self.webdav_list_job.busy()
            && !self.webdav_dirty
            && self.saved_webdav.is_configured()
        {
            self.load_webdav_backups(false, cx);
        }
        cx.notify();
    }

    /// Reload local config snapshot and local backup list without overwriting dirty drafts
    /// or making unsolicited remote WebDAV requests.
    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        self.load_config(cx);
        self.load_local_backups(cx);
    }

    fn on_interval_event(
        &mut self,
        state: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => {
                let raw = state.read(cx).value().to_string();
                self.interval_dirty = raw.trim() != self.auto_backup.interval_hours.to_string();
                cx.notify();
            }
            InputEvent::PressEnter { .. } | InputEvent::Blur => {
                self.commit_interval(window, cx);
            }
            InputEvent::Focus => {}
        }
    }

    fn on_webdav_input_event(
        &mut self,
        _state: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => {
                self.recompute_webdav_dirty(cx);
                self.webdav_error = None;
                cx.notify();
            }
            InputEvent::PressEnter { .. } => {
                if self.webdav_dirty && !self.webdav_save_job.busy() && !self.is_global_busy() {
                    self.save_webdav(window, cx);
                }
            }
            InputEvent::Focus | InputEvent::Blur => {}
        }
    }

    fn read_webdav_draft(&self, cx: &App) -> WebDavSnapshot {
        WebDavSnapshot {
            url: self.webdav_url_input.read(cx).value().to_string(),
            username: self.webdav_username_input.read(cx).value().to_string(),
            password: self.webdav_password_input.read(cx).value().to_string(),
            accept_invalid_certs: self.webdav_accept_invalid_certs,
        }
    }

    fn recompute_webdav_dirty(&mut self, cx: &App) {
        self.webdav_dirty = self.read_webdav_draft(cx) != self.saved_webdav;
    }

    fn is_global_busy(&self) -> bool {
        self.restart_job.busy() || self.confirm_job.busy()
    }

    fn is_local_busy(&self) -> bool {
        self.is_global_busy()
            || self.local_create_job.busy()
            || self.local_import_job.busy()
            || self.local_move_job.busy()
            || self.local_exporting.is_some()
    }

    fn is_webdav_busy(&self) -> bool {
        self.is_global_busy()
            || self.webdav_save_job.busy()
            || self.webdav_backup_job.busy()
            || self.webdav_list_job.busy()
    }

    fn apply_pending_input_sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let interval_changed = if let Some(interval) = self.pending_interval_sync.take()
            && !self.interval_dirty
        {
            self.interval_input
                .update(cx, |input, cx| input.set_value(interval, window, cx));
            true
        } else {
            false
        };
        let webdav_changed = if let Some(webdav) = self.pending_webdav_sync.take()
            && !self.webdav_dirty
        {
            self.webdav_url_input
                .update(cx, |input, cx| input.set_value(webdav.url, window, cx));
            self.webdav_username_input
                .update(cx, |input, cx| input.set_value(webdav.username, window, cx));
            self.webdav_password_input
                .update(cx, |input, cx| input.set_value(webdav.password, window, cx));
            self.webdav_accept_invalid_certs = webdav.accept_invalid_certs;
            true
        } else {
            false
        };
        if interval_changed || webdav_changed {
            cx.notify();
        }
    }

    fn load_config(&self, cx: &mut Context<Self>) {
        self.config_job.start(
            cx,
            async move {
                let verge = Config::verge().await.latest_arc();
                Ok::<_, anyhow::Error>(VergeBackupSnapshot::from_verge(&verge))
            },
            |this, result, cx| {
                if let Ok(snapshot) = result {
                    this.apply_loaded_config(snapshot, cx);
                }
            },
        );
    }

    fn apply_loaded_config(&mut self, snapshot: VergeBackupSnapshot, cx: &App) {
        if !self.auto_job.busy() {
            let interval_changed = self.auto_confirmed.interval_hours != snapshot.auto.interval_hours;
            self.auto_confirmed = snapshot.auto;
            self.auto_backup = snapshot.auto;
            if !self.interval_dirty
                && (interval_changed
                    || self.interval_input.read(cx).value().trim() != snapshot.auto.interval_hours.to_string())
            {
                self.pending_interval_sync = Some(snapshot.auto.interval_hours.to_string());
            }
        }

        if !self.webdav_save_job.busy() {
            let new_sig = snapshot.webdav.signature();
            let sig_changed = new_sig != self.saved_webdav_signature;
            self.saved_webdav = snapshot.webdav.clone();
            self.saved_webdav_signature = new_sig;

            if sig_changed {
                self.reset_webdav_remote_state();
            } else if !self.saved_webdav.is_configured() {
                self.webdav_status = WebDavStatus::Unconfigured;
            } else if self.webdav_status == WebDavStatus::Unconfigured {
                self.webdav_status = WebDavStatus::Unknown;
            }

            if !self.webdav_dirty {
                let current_draft = self.read_webdav_draft(cx);
                if sig_changed || current_draft != snapshot.webdav {
                    self.pending_webdav_sync = Some(snapshot.webdav);
                }
            }
        }
    }

    fn reset_webdav_remote_state(&mut self) {
        self.webdav_list_job.cancel();
        self.webdav_loaded = false;
        self.webdav_rows.clear();
        self.webdav_error = None;
        self.webdav_status = if self.saved_webdav.is_configured() {
            WebDavStatus::Unknown
        } else {
            WebDavStatus::Unconfigured
        };
        if self.history_source == BackupSource::WebDav {
            self.history_page = 0;
        }
    }

    fn load_local_backups(&mut self, cx: &mut Context<Self>) {
        self.local_error = None;
        let unknown_platform = t!("settings.modals.backup.history.unknownPlatform");
        let unknown_time = t!("settings.modals.backup.history.unknownTime");

        self.local_list_job.start(
            cx,
            async move {
                let folder = crate::utils::dirs::configured_backup_dir().await.ok();
                let rows = feat::list_local_backup()
                    .await
                    .map(|items| parse_local_rows(items, &unknown_platform, &unknown_time));
                Ok((folder, rows))
            },
            |this, result, _cx| {
                let result = result.and_then(|(folder, rows)| {
                    this.local_folder = folder;
                    rows
                });
                match result {
                    Ok(rows) => {
                        this.local_rows = rows;
                        this.local_error = None;
                        this.clamp_history_page();
                    }
                    Err(err) => {
                        // Rows from another folder must not stay actionable.
                        this.local_rows.clear();
                        this.history_page = 0;
                        this.local_error = Some(err.to_string());
                        kit::error(err);
                    }
                }
            },
        );
    }

    fn load_webdav_backups(&mut self, notify_success: bool, cx: &mut Context<Self>) {
        if self.webdav_dirty {
            kit::error(t!("settings.modals.backup.messages.saveBeforeRemote"));
            return;
        }
        if !self.saved_webdav.is_configured() {
            self.webdav_status = WebDavStatus::Unconfigured;
            self.webdav_loaded = false;
            self.webdav_rows.clear();
            self.webdav_error = Some(t!("settings.modals.backup.manual.webdav").to_string());
            cx.notify();
            return;
        }

        let expected_sig = self.saved_webdav_signature.clone();
        self.webdav_error = None;
        let unknown_platform = t!("settings.modals.backup.history.unknownPlatform");
        let unknown_time = t!("settings.modals.backup.history.unknownTime");

        self.webdav_list_job.start(
            cx,
            async move {
                let items = feat::list_wevdav_backup().await?;
                Ok(parse_webdav_rows(items, &unknown_platform, &unknown_time))
            },
            move |this, result, _cx| {
                if expected_sig != this.saved_webdav_signature {
                    return;
                }
                match result {
                    Ok(rows) => {
                        this.webdav_rows = rows;
                        this.webdav_loaded = true;
                        this.webdav_status = WebDavStatus::Ready;
                        this.webdav_error = None;
                        this.clamp_history_page();
                        if notify_success {
                            kit::notice(t!("settings.modals.backup.messages.webdavRefreshSuccess"));
                        }
                    }
                    Err(err) => {
                        let detail = describe_webdav_failure(&err);
                        this.webdav_rows.clear();
                        this.webdav_loaded = true;
                        this.webdav_status = WebDavStatus::Failed;
                        this.webdav_error = Some(detail.clone());
                        this.clamp_history_page();
                        kit::error(format::template(
                            &t!("settings.modals.backup.messages.webdavRefreshFailed"),
                            &[("{{error}}", &detail)],
                        ));
                    }
                }
            },
        );
    }

    fn toggle_auto_schedule(&mut self, checked: bool, cx: &mut Context<Self>) {
        if self.auto_job.busy() || self.is_global_busy() {
            return;
        }
        let mut next = self.auto_backup;
        next.schedule_enabled = checked;
        let payload = IVerge {
            enable_auto_backup_schedule: Some(checked),
            auto_backup_interval_hours: Some(next.interval_hours),
            ..IVerge::default()
        };
        self.apply_auto_patch(next, payload, cx);
    }

    fn toggle_auto_on_change(&mut self, checked: bool, cx: &mut Context<Self>) {
        if self.auto_job.busy() || self.is_global_busy() {
            return;
        }
        let mut next = self.auto_backup;
        next.on_change = checked;
        let payload = IVerge {
            auto_backup_on_change: Some(checked),
            ..IVerge::default()
        };
        self.apply_auto_patch(next, payload, cx);
    }

    fn commit_interval(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.auto_job.busy() || self.is_global_busy() || !self.auto_backup.schedule_enabled {
            return;
        }
        let raw = self.interval_input.read(cx).value().to_string();
        let Some(clamped) = parse_interval_hours(&raw) else {
            self.interval_dirty = false;
            let fallback = self.auto_backup.interval_hours.to_string();
            self.interval_input
                .update(cx, |input, cx| input.set_value(fallback, window, cx));
            cx.notify();
            return;
        };

        self.interval_dirty = false;
        let normalized = clamped.to_string();
        if raw.trim() != normalized {
            self.interval_input
                .update(cx, |input, cx| input.set_value(normalized, window, cx));
        }

        if clamped == self.auto_backup.interval_hours {
            cx.notify();
            return;
        }

        let mut next = self.auto_backup;
        next.interval_hours = clamped;
        let payload = IVerge {
            auto_backup_interval_hours: Some(clamped),
            ..IVerge::default()
        };
        self.apply_auto_patch(next, payload, cx);
    }

    fn apply_auto_patch(&mut self, next: AutoBackupSnapshot, payload: IVerge, cx: &mut Context<Self>) {
        self.auto_backup = next;
        self.config_job.cancel();
        self.auto_job.start(
            cx,
            async move { Ok(feat::patch_verge_config(payload).await?) },
            move |this, result, _cx| match result {
                Ok(()) => {
                    this.auto_confirmed = next;
                    this.auto_backup = next;
                }
                Err(err) => {
                    this.auto_backup = this.auto_confirmed;
                    if !this.interval_dirty {
                        this.pending_interval_sync = Some(this.auto_confirmed.interval_hours.to_string());
                    }
                    kit::error(err);
                }
            },
        );
    }

    fn focus_webdav_error(&mut self, err: WebDavFieldError, window: &mut Window, cx: &mut Context<Self>) {
        let message = match err {
            WebDavFieldError::UrlRequired => {
                self.webdav_url_input.read(cx).focus_handle(cx).focus(window, cx);
                t!("settings.modals.backup.messages.webdavUrlRequired")
            }
            WebDavFieldError::InvalidUrl => {
                self.webdav_url_input.read(cx).focus_handle(cx).focus(window, cx);
                t!("settings.modals.backup.messages.invalidWebdavUrl")
            }
            WebDavFieldError::UsernameRequired => {
                self.webdav_username_input.read(cx).focus_handle(cx).focus(window, cx);
                t!("settings.modals.backup.messages.usernameRequired")
            }
            WebDavFieldError::PasswordRequired => {
                self.webdav_password_input.read(cx).focus_handle(cx).focus(window, cx);
                t!("settings.modals.backup.messages.passwordRequired")
            }
        };
        self.webdav_error = Some(message.to_string());
        kit::error(message);
        cx.notify();
    }

    fn save_webdav(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.webdav_save_job.busy() || self.is_global_busy() {
            return;
        }
        let draft = self.read_webdav_draft(cx);
        let validated = match validate_webdav_credentials(&draft.url, &draft.username, &draft.password) {
            // The switch alone has no server to apply to.
            Ok(WebDavValidation::Clear) if draft.accept_invalid_certs && !self.saved_webdav.is_configured() => {
                self.focus_webdav_error(WebDavFieldError::UrlRequired, window, cx);
                return;
            }
            Ok(valid) => valid,
            Err(err) => {
                self.focus_webdav_error(err, window, cx);
                return;
            }
        };

        let next_saved = match validated {
            WebDavValidation::Clear => WebDavSnapshot::default(),
            WebDavValidation::Save {
                url,
                username,
                password,
            } => WebDavSnapshot {
                url,
                username,
                password,
                accept_invalid_certs: draft.accept_invalid_certs,
            },
        };

        self.webdav_error = None;
        self.config_job.cancel();
        let payload = next_saved.clone();
        self.webdav_save_job.start(
            cx,
            async move {
                feat::save_webdav_config(
                    payload.url,
                    payload.username,
                    payload.password,
                    payload.accept_invalid_certs,
                )
                .await
            },
            move |this, result, _cx| match result {
                Ok(()) => {
                    this.saved_webdav = next_saved.clone();
                    this.saved_webdav_signature = next_saved.signature();
                    this.webdav_dirty = false;
                    this.pending_webdav_sync = Some(next_saved);
                    this.reset_webdav_remote_state();
                    kit::notice(t!("settings.modals.backup.messages.webdavConfigSaved"));
                }
                Err(err) => {
                    let detail = err.to_string();
                    this.webdav_error = Some(detail.clone());
                    kit::error(format::template(
                        &t!("settings.modals.backup.messages.webdavConfigSaveFailed"),
                        &[("{{error}}", &detail)],
                    ));
                }
            },
        );
    }

    fn discard_webdav_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.webdav_save_job.busy() {
            return;
        }
        let saved = self.saved_webdav.clone();
        self.webdav_url_input
            .update(cx, |input, cx| input.set_value(saved.url, window, cx));
        self.webdav_username_input
            .update(cx, |input, cx| input.set_value(saved.username, window, cx));
        self.webdav_password_input
            .update(cx, |input, cx| input.set_value(saved.password, window, cx));
        self.webdav_accept_invalid_certs = saved.accept_invalid_certs;
        self.webdav_dirty = false;
        self.webdav_error = None;
        self.pending_webdav_sync = None;
        cx.notify();
    }

    fn create_local_backup(&self, cx: &mut Context<Self>) {
        if self.is_local_busy() {
            return;
        }
        self.local_create_job
            .start(cx, feat::create_local_backup(), |this, result, cx| match result {
                Ok(()) => {
                    kit::notice(t!("settings.modals.backup.messages.localBackupCreated"));
                    this.show_history(BackupSource::Local, cx);
                    this.load_local_backups(cx);
                }
                Err(err) => {
                    let base = t!("settings.modals.backup.messages.localBackupFailed");
                    kit::error(format!("{base}: {err}"));
                }
            });
    }

    fn import_local_backup(&self, cx: &mut Context<Self>) {
        if self.is_local_busy() {
            return;
        }
        self.local_import_job.start(
            cx,
            async move {
                let Some(handle) = rfd::AsyncFileDialog::new()
                    .add_filter("Backup File", &["zip"])
                    .pick_file()
                    .await
                else {
                    return Ok(None);
                };
                let path = handle.path().to_string_lossy().into_owned();
                let imported = feat::import_local_backup(path.into()).await?;
                Ok(Some(imported))
            },
            |this, result, cx| match result {
                Ok(Some(_)) => {
                    kit::notice(t!("settings.modals.backup.messages.localBackupImported"));
                    this.show_history(BackupSource::Local, cx);
                    this.load_local_backups(cx);
                }
                Ok(None) => {}
                Err(err) => {
                    let detail = err.to_string();
                    kit::error(format::template(
                        &t!("settings.modals.backup.messages.localBackupImportFailed"),
                        &[("{{error}}", &detail)],
                    ));
                }
            },
        );
    }

    fn export_local_backup(&mut self, filename: String, cx: &mut Context<Self>) {
        if self.is_local_busy() {
            return;
        }
        self.local_exporting = Some(filename.clone());
        cx.notify();

        kit::run(
            cx,
            Box::pin(async move {
                let Some(handle) = rfd::AsyncFileDialog::new()
                    .set_file_name(filename.as_str())
                    .add_filter("Backup File", &["zip"])
                    .save_file()
                    .await
                else {
                    return Ok(false);
                };
                let dest = handle.path().to_string_lossy().into_owned();
                feat::export_local_backup(filename.into(), dest.into()).await?;
                Ok(true)
            }),
            |this, result, _cx| {
                this.local_exporting = None;
                match result {
                    Ok(true) => kit::notice(t!("settings.modals.backup.messages.localBackupExported")),
                    Ok(false) => {}
                    Err(err) => {
                        let base = t!("settings.modals.backup.messages.localBackupExportFailed");
                        kit::error(format!("{base}: {err}"));
                    }
                }
            },
        );
    }

    /// `pick` asks for a folder first; otherwise backups return to the default one.
    fn change_backup_folder(&self, pick: bool, cx: &mut Context<Self>) {
        if self.is_local_busy() {
            return;
        }
        self.local_move_job.start(
            cx,
            async move {
                let dir = if pick {
                    let Some(folder) = rfd::AsyncFileDialog::new().pick_folder().await else {
                        return Ok(false);
                    };
                    let path = folder.path().to_str().map(str::to_owned);
                    Some(path.ok_or_else(|| anyhow::anyhow!("The folder path is not valid Unicode"))?)
                } else {
                    None
                };
                feat::set_local_backup_dir(dir.map(Into::into)).await?;
                Ok(true)
            },
            |this, result, cx| match result {
                Ok(true) => {
                    this.history_page = 0;
                    this.load_local_backups(cx);
                }
                Ok(false) => {}
                Err(err) => kit::error(err),
            },
        );
    }

    fn open_backup_folder(cx: &Context<Self>) {
        kit::run(cx, feat::open_local_backup_folder(), |_, result, _| {
            if let Err(err) = result {
                kit::error(err);
            }
        });
    }

    fn create_webdav_backup(&mut self, cx: &mut Context<Self>) {
        if self.is_webdav_busy() || self.webdav_dirty {
            return;
        }
        if !self.saved_webdav.is_configured() {
            self.webdav_status = WebDavStatus::Unconfigured;
            self.webdav_error = Some(t!("settings.modals.backup.manual.webdav").to_string());
            cx.notify();
            return;
        }

        let expected_sig = self.saved_webdav_signature.clone();
        self.webdav_error = None;
        self.webdav_backup_job
            .start(cx, feat::create_backup_and_upload_webdav(), move |this, result, cx| {
                if expected_sig != this.saved_webdav_signature {
                    return;
                }
                match result {
                    Ok(()) => {
                        this.webdav_status = WebDavStatus::Ready;
                        this.webdav_error = None;
                        kit::notice(t!("settings.modals.backup.messages.backupCreated"));
                        this.section = Section::History;
                        this.history_source = BackupSource::WebDav;
                        this.history_page = 0;
                        this.load_webdav_backups(false, cx);
                    }
                    Err(err) => {
                        let detail = describe_webdav_failure(&err);
                        this.webdav_status = WebDavStatus::Failed;
                        this.webdav_error = Some(detail.clone());
                        kit::error(format::template(
                            &t!("settings.modals.backup.messages.backupFailed"),
                            &[("{{error}}", &detail)],
                        ));
                    }
                }
            });
    }

    fn request_confirm(
        &mut self,
        action: ConfirmAction,
        source: BackupSource,
        filename: String,
        cx: &mut Context<Self>,
    ) {
        if self.is_global_busy() {
            return;
        }
        self.pending_confirmation = Some(PendingConfirmation {
            action,
            source,
            filename,
        });
        cx.notify();
    }

    fn cancel_confirm(&mut self, cx: &mut Context<Self>) {
        if self.confirm_job.busy() {
            return;
        }
        self.pending_confirmation = None;
        cx.notify();
    }

    fn execute_confirm(&self, cx: &mut Context<Self>) {
        if self.is_global_busy() {
            return;
        }
        let Some(confirm) = self.pending_confirmation.clone() else {
            return;
        };

        let expected_sig = self.saved_webdav_signature.clone();
        let confirm_for_done = confirm.clone();
        self.confirm_job.start(
            cx,
            async move {
                let filename = confirm.filename.into();
                match (confirm.action, confirm.source) {
                    (ConfirmAction::Delete, BackupSource::Local) => feat::delete_local_backup(filename).await,
                    (ConfirmAction::Delete, BackupSource::WebDav) => feat::delete_webdav_backup(filename).await,
                    (ConfirmAction::Restore, BackupSource::Local) => feat::restore_local_backup(filename).await,
                    (ConfirmAction::Restore, BackupSource::WebDav) => feat::restore_webdav_backup(filename).await,
                }
            },
            move |this, result, cx| match result {
                Ok(()) => {
                    this.pending_confirmation = None;
                    this.on_confirm_success(confirm_for_done, &expected_sig, cx);
                }
                Err(err) => kit::error(describe_webdav_failure(&err)),
            },
        );
    }

    fn on_confirm_success(&mut self, confirm: PendingConfirmation, expected_sig: &str, cx: &mut Context<Self>) {
        match (confirm.action, confirm.source) {
            (ConfirmAction::Delete, BackupSource::Local) => {
                self.local_rows.retain(|row| row.filename != confirm.filename);
                self.clamp_history_page();
                self.load_local_backups(cx);
            }
            (ConfirmAction::Delete, BackupSource::WebDav) => {
                if expected_sig == self.saved_webdav_signature {
                    self.webdav_rows.retain(|row| row.filename != confirm.filename);
                    self.clamp_history_page();
                }
            }
            (ConfirmAction::Restore, _) => {
                kit::notice(t!("settings.modals.backup.messages.restoreSuccess"));
                self.schedule_restart(cx);
            }
        }
    }

    fn schedule_restart(&self, cx: &mut Context<Self>) {
        self.restart_job.start(
            cx,
            async move {
                tokio::time::sleep(Duration::from_secs(1)).await;
                feat::restart_app().await;
                Ok(())
            },
            |_this, result, _cx| {
                if let Err(err) = result {
                    kit::error(err);
                }
            },
        );
    }

    const fn active_rows(&self) -> &[BackupRow] {
        match self.history_source {
            BackupSource::Local => self.local_rows.as_slice(),
            BackupSource::WebDav => self.webdav_rows.as_slice(),
        }
    }

    fn clamp_history_page(&mut self) {
        let total = self.active_rows().len();
        let (page, _, _, _) = pagination_bounds(total, self.history_page);
        self.history_page = page;
    }

    fn history_summary(&self) -> SharedString {
        if self.history_source == BackupSource::WebDav {
            if !self.saved_webdav.is_configured() {
                return t!("settings.modals.backup.manual.webdav");
            }
            if !self.webdav_loaded {
                return t!("settings.modals.backup.history.loadHint");
            }
            if self.webdav_status == WebDavStatus::Failed {
                return self
                    .webdav_error
                    .clone()
                    .map_or_else(|| t!("settings.modals.backup.manual.webdav"), SharedString::from);
            }
        }

        let rows = self.active_rows();
        let Some(latest) = rows.first() else {
            return t!("settings.modals.backup.history.empty");
        };
        let recent = latest.backup_time.map_or_else(
            || latest.display_time.clone(),
            |dt| format::relative_time(dt, Utc::now()),
        );
        format::template(
            &t!("settings.modals.backup.history.summary"),
            &[("{{count}}", &rows.len().to_string()), ("{{recent}}", &recent)],
        )
        .into()
    }

    fn render_auto_backup_card(&self, cx: &Context<Self>) -> Div {
        let controls_disabled = self.auto_job.busy() || self.is_global_busy();
        let interval_disabled = self.is_global_busy() || !self.auto_backup.schedule_enabled;
        let border = cx.theme().border;
        let schedule_checked = self.auto_backup.schedule_enabled;
        let change_checked = self.auto_backup.on_change;
        let view = cx.entity().downgrade();
        let schedule_view = view.clone();
        let change_view = view;

        let schedule_row = kit::setting_row(
            t!("settings.modals.backup.auto.scheduleLabel"),
            Some(t!("settings.modals.backup.auto.scheduleHelper")),
            controls_disabled,
            move |disabled| {
                Switch::new("backups-auto-schedule")
                    .small()
                    .checked(schedule_checked)
                    .disabled(disabled)
                    .on_change(move |checked: &bool, _window, cx| {
                        let _ = schedule_view.update(cx, |this, cx| this.toggle_auto_schedule(*checked, cx));
                    })
            },
            cx,
        )
        .pb_3()
        .border_b_1()
        .border_color(border);

        let interval_input = self.interval_input.clone();
        let hours = t!("shared.units.hours");
        let interval_row = kit::setting_row(
            t!("settings.modals.backup.auto.intervalLabel"),
            Some(format!("{MIN_INTERVAL_HOURS}–{MAX_INTERVAL_HOURS} {hours}").into()),
            interval_disabled,
            move |disabled| {
                kit::row()
                    .child(
                        div()
                            .w(px(110.))
                            .child(Input::new(&interval_input).small().disabled(disabled)),
                    )
                    .child(kit::muted(hours, cx))
            },
            cx,
        )
        .py_3()
        .border_b_1()
        .border_color(border);

        let change_row = kit::setting_row(
            t!("settings.modals.backup.auto.changeLabel"),
            Some(t!("settings.modals.backup.auto.changeHelper")),
            controls_disabled,
            move |disabled| {
                Switch::new("backups-auto-on-change")
                    .small()
                    .checked(change_checked)
                    .disabled(disabled)
                    .on_change(move |checked: &bool, _window, cx| {
                        let _ = change_view.update(cx, |this, cx| this.toggle_auto_on_change(*checked, cx));
                    })
            },
            cx,
        )
        .pt_3();

        kit::card(cx)
            .child(kit::heading(t!("settings.modals.backup.auto.title")))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(schedule_row)
                    .child(interval_row)
                    .child(change_row),
            )
    }

    fn render_manual_backup_card(&self, cx: &Context<Self>) -> Div {
        let local_busy = self.is_local_busy();
        let remote_busy = self.is_webdav_busy();
        let history = t!("settings.modals.backup.actions.viewHistory");
        let backup = t!("settings.modals.backup.actions.backup");
        kit::card(cx)
            .child(kit::heading(t!("settings.modals.backup.manual.title")))
            .child(
                kit::column()
                    .gap_1()
                    .child(t!("settings.modals.backup.tabs.local"))
                    .child(kit::muted(t!("settings.modals.backup.manual.local"), cx))
                    .child(
                        kit::row()
                            .flex_wrap()
                            .child(
                                kit::button("backups-local-create", backup.clone())
                                    .primary()
                                    .disabled(local_busy)
                                    .when(self.local_create_job.busy(), kit::loading_button)
                                    .on_click(cx.listener(|this, _, _, cx| this.create_local_backup(cx))),
                            )
                            .child(
                                kit::button("backups-local-history", history.clone())
                                    .outline()
                                    .disabled(local_busy)
                                    .on_click(cx.listener(|this, _, _, cx| this.show_history(BackupSource::Local, cx))),
                            )
                            .child(
                                kit::button(
                                    "backups-local-import",
                                    t!("settings.modals.backup.actions.importBackup"),
                                )
                                .ghost()
                                .disabled(local_busy)
                                .when(self.local_import_job.busy(), kit::loading_button)
                                .on_click(cx.listener(|this, _, _, cx| this.import_local_backup(cx))),
                            ),
                    ),
            )
            .child(
                kit::column()
                    .gap_1()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .pt_2()
                    .child(
                        kit::row()
                            .justify_between()
                            .child(t!("settings.modals.backup.tabs.webdav"))
                            .child(self.render_webdav_status_badge(cx)),
                    )
                    .child(kit::muted(t!("settings.modals.backup.manual.webdav"), cx))
                    .child(
                        kit::row()
                            .flex_wrap()
                            .child(
                                kit::button("backups-remote-create", backup)
                                    .primary()
                                    .disabled(remote_busy)
                                    .when(self.webdav_backup_job.busy(), kit::loading_button)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if this.webdav_dirty || !this.saved_webdav.is_configured() {
                                            this.section = Section::WebDav;
                                            cx.notify();
                                        } else {
                                            this.create_webdav_backup(cx);
                                        }
                                    })),
                            )
                            .child(
                                kit::button("backups-remote-history", history)
                                    .outline()
                                    .disabled(remote_busy)
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.show_history(BackupSource::WebDav, cx)),
                                    ),
                            )
                            .child(
                                kit::button(
                                    "backups-remote-config",
                                    t!("settings.modals.backup.manual.configureWebdav"),
                                )
                                .ghost()
                                .disabled(remote_busy)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.section = Section::WebDav;
                                    cx.notify();
                                })),
                            ),
                    ),
            )
    }

    fn render_webdav_status_badge(&self, cx: &App) -> Div {
        let (label, color) = match self.webdav_status {
            WebDavStatus::Unconfigured => (
                t!("settings.modals.backup.webdav.unconfigured"),
                cx.theme().muted_foreground,
            ),
            WebDavStatus::Unknown => (t!("settings.modals.backup.webdav.unchecked"), cx.theme().info),
            WebDavStatus::Ready => (t!("settings.modals.backup.webdav.ready"), cx.theme().success),
            WebDavStatus::Failed => (t!("settings.modals.backup.webdav.failed"), cx.theme().danger),
        };

        div()
            .px_2()
            .py_0p5()
            .rounded(px(style::RADIUS_PILL))
            .border_1()
            .border_color(color.opacity(0.35))
            .bg(color.opacity(0.12))
            .text_size(px(style::TEXT_XS))
            .font_weight(FontWeight::MEDIUM)
            .text_color(color)
            .child(label)
    }

    fn render_webdav_card(&self, cx: &Context<Self>) -> Div {
        let fields_disabled = self.webdav_save_job.busy() || self.is_global_busy();
        let save_disabled = !self.webdav_dirty || fields_disabled;
        let remote_disabled = self.is_webdav_busy() || self.webdav_dirty || !self.saved_webdav.is_configured();
        let certs_checked = self.webdav_accept_invalid_certs;
        let certs_view = cx.entity().downgrade();

        let header = kit::row()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .min_w_0()
                    .child(kit::heading(t!("settings.modals.backup.webdav.title")))
                    .child(kit::muted(t!("settings.modals.backup.manual.webdav"), cx)),
            )
            .child(self.render_webdav_status_badge(cx));

        let url_field = kit::column()
            .gap_1()
            .child(kit::muted(t!("settings.modals.backup.fields.webdavUrl"), cx))
            .child(Input::new(&self.webdav_url_input).small().disabled(fields_disabled));

        let credentials_row = div()
            .flex()
            .gap_3()
            .child(
                kit::column()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(kit::muted(t!("settings.modals.backup.fields.username"), cx))
                    .child(
                        Input::new(&self.webdav_username_input)
                            .small()
                            .disabled(fields_disabled),
                    ),
            )
            .child(
                kit::column()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(kit::muted(t!("shared.labels.password"), cx))
                    .child(
                        Input::new(&self.webdav_password_input)
                            .small()
                            .mask_toggle()
                            .disabled(fields_disabled),
                    ),
            );

        let certificates_row = kit::setting_row(
            t!("settings.modals.backup.webdav.acceptInvalidCerts"),
            Some(t!("settings.modals.backup.webdav.acceptInvalidCertsHelper")),
            fields_disabled,
            move |disabled| {
                Switch::new("backups-webdav-invalid-certs")
                    .small()
                    .checked(certs_checked)
                    .disabled(disabled)
                    .on_change(move |checked: &bool, _window, cx| {
                        let _ = certs_view.update(cx, |this, cx| {
                            this.webdav_accept_invalid_certs = *checked;
                            this.recompute_webdav_dirty(cx);
                            this.webdav_error = None;
                            cx.notify();
                        });
                    })
            },
            cx,
        );

        let actions = kit::row()
            .justify_between()
            .gap_3()
            .flex_wrap()
            .child(
                kit::row()
                    .flex_wrap()
                    .child(
                        kit::button("backups-webdav-save", t!("shared.actions.save"))
                            .primary()
                            .disabled(save_disabled)
                            .when(self.webdav_save_job.busy(), kit::loading_button)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.save_webdav(window, cx);
                            })),
                    )
                    .when(self.webdav_dirty, |el| {
                        el.child(
                            kit::button("backups-webdav-discard", t!("shared.actions.cancel"))
                                .ghost()
                                .disabled(fields_disabled)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.discard_webdav_draft(window, cx);
                                })),
                        )
                    }),
            )
            .child(
                kit::row()
                    .flex_wrap()
                    .child(
                        kit::button("backups-webdav-backup", t!("settings.modals.backup.actions.backup"))
                            .primary()
                            .disabled(remote_disabled)
                            .when(self.webdav_backup_job.busy(), kit::loading_button)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.create_webdav_backup(cx);
                            })),
                    )
                    .child(
                        kit::button("backups-webdav-refresh", t!("shared.actions.refresh"))
                            .outline()
                            .disabled(remote_disabled)
                            .when_else(self.webdav_list_job.busy(), kit::loading_button, |button| {
                                button.icon(IconName::RefreshCw)
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.load_webdav_backups(true, cx);
                            })),
                    ),
            );

        kit::card(cx)
            .child(header)
            .child(url_field)
            .child(credentials_row)
            .child(certificates_row)
            .when_some(self.webdav_error.as_ref(), |el, message| {
                el.child(kit::banner(Tone::Error, None, message.clone(), None, cx))
            })
            .when(self.webdav_dirty, |el| {
                el.child(kit::muted(t!("settings.modals.backup.webdav.unsavedHint"), cx))
            })
            .child(actions)
    }

    fn render_history_card(&self, cx: &Context<Self>) -> Div {
        let is_local = self.history_source == BackupSource::Local;
        let selected_index = usize::from(!is_local);
        let busy = if is_local {
            self.is_local_busy() || self.local_list_job.busy()
        } else {
            self.is_webdav_busy()
        };
        let rows = self.active_rows();
        let (current_page, page_count, start, end) = pagination_bounds(rows.len(), self.history_page);
        let visible_rows = &rows[start..end];

        let refreshing = if is_local {
            self.local_list_job.busy()
        } else {
            self.webdav_list_job.busy()
        };
        let refresh_disabled = if is_local {
            busy
        } else {
            busy || self.webdav_dirty || !self.saved_webdav.is_configured()
        };

        let header = kit::row()
            .justify_between()
            .gap_3()
            .flex_wrap()
            .child(kit::heading(t!("settings.modals.backup.history.title")))
            .child(
                kit::row()
                    .child(
                        TabBar::new("backups-history-tabs")
                            .segmented()
                            .small()
                            .selected_index(selected_index)
                            .on_click(cx.listener(|this, idx: &usize, _, cx| {
                                if this.is_global_busy() {
                                    return;
                                }
                                let next = if *idx == 0 {
                                    BackupSource::Local
                                } else {
                                    BackupSource::WebDav
                                };
                                if this.history_source != next {
                                    this.show_history(next, cx);
                                }
                            }))
                            .child(
                                Tab::new()
                                    .label(t!("settings.modals.backup.tabs.local"))
                                    .disabled(self.is_global_busy()),
                            )
                            .child(
                                Tab::new()
                                    .label(t!("settings.modals.backup.tabs.webdav"))
                                    .disabled(self.is_global_busy()),
                            ),
                    )
                    .child(
                        kit::button("backups-history-refresh", t!("shared.actions.refresh"))
                            .outline()
                            .disabled(refresh_disabled)
                            .when_else(refreshing, kit::loading_button, |button| {
                                button.icon(IconName::RefreshCw)
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.history_source == BackupSource::Local {
                                    this.load_local_backups(cx);
                                } else {
                                    this.load_webdav_backups(true, cx);
                                }
                            })),
                    ),
            );

        let list_body = if visible_rows.is_empty() {
            self.render_history_empty(is_local, cx)
        } else {
            let border = cx.theme().border;
            div()
                .flex()
                .flex_col()
                .rounded(px(style::RADIUS_MD))
                .border_1()
                .border_color(border)
                .overflow_hidden()
                .children(
                    visible_rows
                        .iter()
                        .enumerate()
                        .map(|(idx, row)| self.render_history_row(idx, row, is_local, busy, idx > 0, cx)),
                )
        };

        kit::card(cx)
            .child(header)
            .when(is_local, |el| el.child(self.render_backup_folder(cx)))
            .child(kit::muted(self.history_summary(), cx))
            .when_some(
                is_local.then_some(self.local_error.as_ref()).flatten(),
                |el, message| el.child(kit::banner(Tone::Error, None, message.clone(), None, cx)),
            )
            .child(list_body)
            .when(page_count > 1, |el| {
                el.child(self.render_pagination(current_page, page_count, busy, cx))
            })
    }

    fn render_backup_folder(&self, cx: &Context<Self>) -> Div {
        let busy = self.is_local_busy() || self.local_list_job.busy();
        let picked = self.local_folder.as_ref().is_some_and(|(_, picked)| *picked);
        let path = self
            .local_folder
            .as_ref()
            .map_or_default(|(path, _)| path.display().to_string());

        kit::column()
            .gap_1()
            .pb_3()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .child(t!("settings.modals.backup.folder.title")),
            )
            // A long path wraps instead of widening the card.
            .child(div().w_full().min_w_0().child(path))
            .child(kit::muted(t!("settings.modals.backup.folder.hint"), cx))
            .child(
                kit::row()
                    .flex_wrap()
                    .child(
                        kit::button("backups-folder-change", t!("settings.modals.backup.folder.change"))
                            .outline()
                            .disabled(busy)
                            .when(self.local_move_job.busy(), kit::loading_button)
                            .on_click(cx.listener(|this, _, _, cx| this.change_backup_folder(true, cx))),
                    )
                    .child(
                        kit::button("backups-folder-open", t!("settings.modals.backup.folder.open"))
                            .ghost()
                            .disabled(busy)
                            .on_click(cx.listener(|_, _, _, cx| Self::open_backup_folder(cx))),
                    )
                    .when(picked, |el| {
                        el.child(
                            kit::button("backups-folder-default", t!("settings.modals.backup.folder.useDefault"))
                                .ghost()
                                .disabled(busy)
                                .on_click(cx.listener(|this, _, _, cx| this.change_backup_folder(false, cx))),
                        )
                    }),
            )
    }

    fn render_history_empty(&self, is_local: bool, cx: &Context<Self>) -> Div {
        let container = div()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_2()
            .py_6()
            .px_4()
            .rounded(px(style::RADIUS_MD))
            .border_1()
            .border_color(cx.theme().border);

        if is_local {
            let label = if self.local_list_job.busy() {
                t!("shared.statuses.loading")
            } else {
                t!("settings.modals.backup.history.empty")
            };
            return container.child(kit::muted(label, cx));
        }

        if self.webdav_list_job.busy() {
            return container.child(kit::muted(t!("shared.statuses.loading"), cx));
        }

        if !self.saved_webdav.is_configured() {
            return container.child(kit::muted(t!("settings.modals.backup.manual.webdav"), cx));
        }

        if !self.webdav_loaded {
            return container
                .child(kit::muted(t!("settings.modals.backup.history.loadHint"), cx))
                .child(
                    kit::button("backups-webdav-load", t!("shared.actions.refresh"))
                        .outline()
                        .icon(IconName::RefreshCw)
                        .disabled(self.webdav_dirty || self.is_webdav_busy())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.load_webdav_backups(false, cx);
                        })),
                );
        }

        if self.webdav_status == WebDavStatus::Failed {
            return container
                .child(kit::muted(t!("settings.modals.backup.webdav.failed"), cx))
                .child(
                    kit::button("backups-webdav-retry", t!("shared.actions.retry"))
                        .outline()
                        .disabled(self.webdav_dirty || self.is_webdav_busy())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.load_webdav_backups(true, cx);
                        })),
                );
        }

        container.child(kit::muted(t!("settings.modals.backup.history.empty"), cx))
    }

    fn render_history_row(
        &self,
        idx: usize,
        row: &BackupRow,
        is_local: bool,
        busy: bool,
        with_top_border: bool,
        cx: &Context<Self>,
    ) -> Div {
        let filename_export = row.filename.clone();
        let filename_delete = row.filename.clone();
        let filename_restore = row.filename.clone();
        let source = if is_local {
            BackupSource::Local
        } else {
            BackupSource::WebDav
        };
        let is_exporting = self.local_exporting.as_deref() == Some(row.filename.as_str());

        let meta = match row.size_label.as_deref() {
            Some(size) => format!("{} · {} · {size}", row.platform, row.display_time),
            None => format!("{} · {}", row.platform, row.display_time),
        };
        let border = cx.theme().border;

        kit::row()
            .justify_between()
            .gap_3()
            .px_3()
            .py_2p5()
            .when(with_top_border, |el| el.border_t_1().border_color(border))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .truncate()
                            .child(row.filename.clone()),
                    )
                    .child(kit::muted(meta, cx)),
            )
            .child(
                kit::row()
                    .flex_shrink_0()
                    .when(is_local, |el| {
                        el.child(
                            kit::button(
                                SharedString::from(format!("backups-row-export-{idx}")),
                                t!("settings.modals.backup.actions.export"),
                            )
                            .ghost()
                            .disabled(busy)
                            .when(is_exporting, kit::loading_button)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.export_local_backup(filename_export.clone(), cx);
                            })),
                        )
                    })
                    .child(
                        kit::button(
                            SharedString::from(format!("backups-row-restore-{idx}")),
                            t!("settings.modals.backup.actions.restore"),
                        )
                        .ghost()
                        .icon(IconName::Undo2)
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.request_confirm(ConfirmAction::Restore, source, filename_restore.clone(), cx);
                        })),
                    )
                    .child(
                        kit::button(
                            SharedString::from(format!("backups-row-delete-{idx}")),
                            t!("shared.actions.delete"),
                        )
                        .ghost()
                        .icon(IconName::Delete)
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.request_confirm(ConfirmAction::Delete, source, filename_delete.clone(), cx);
                        })),
                    ),
            )
    }

    fn render_pagination(&self, current_page: usize, page_count: usize, busy: bool, cx: &Context<Self>) -> Div {
        kit::row()
            .justify_end()
            .child(kit::muted(format!("{} / {page_count}", current_page + 1), cx))
            .child(
                kit::button("backups-page-prev", t!("shared.actions.previous"))
                    .ghost()
                    .icon(IconName::ChevronLeft)
                    .disabled(busy || current_page == 0)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.history_page = current_page.saturating_sub(1);
                        cx.notify();
                    })),
            )
            .child(
                kit::button("backups-page-next", t!("shared.actions.next"))
                    .ghost()
                    .icon(IconName::ChevronRight)
                    .disabled(busy || current_page + 1 >= page_count)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.history_page = (current_page + 1).min(page_count.saturating_sub(1));
                        cx.notify();
                    })),
            )
    }

    fn render_confirmation_overlay(
        &self,
        confirm: &PendingConfirmation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_delete = confirm.action == ConfirmAction::Delete;
        let title = if is_delete {
            t!("settings.modals.backup.actions.deleteBackup")
        } else {
            t!("settings.modals.backup.actions.restoreBackup")
        };
        let message = if is_delete {
            t!("settings.modals.backup.messages.confirmDelete")
        } else {
            t!("settings.modals.backup.messages.confirmRestore")
        };
        let body = kit::column()
            .child(div().text_size(px(style::TEXT_MD)).child(message))
            .child(
                div()
                    .px_3()
                    .py_2()
                    .rounded(px(style::RADIUS_MD))
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().muted)
                    .text_size(px(style::TEXT_SM))
                    .text_color(cx.theme().muted_foreground)
                    .child(confirm.filename.clone()),
            );
        let view = cx.entity().downgrade();
        kit::confirm_dialog(
            Modal {
                id: "backups-confirm",
                focus: &self.confirm_focus,
                title,
                width: 420.,
                busy: self.confirm_job.busy(),
            },
            body,
            t!("shared.actions.confirm"),
            is_delete,
            move |command, _window, cx| {
                let _ = view.update(cx, |this, cx| match command {
                    ModalAction::Cancel => this.cancel_confirm(cx),
                    ModalAction::Confirm => this.execute_confirm(cx),
                });
            },
            window,
            cx,
        )
    }
}

impl Render for Backups {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.pending_interval_sync.is_some() || self.pending_webdav_sync.is_some() {
            cx.defer_in(window, |this, window, cx| {
                this.apply_pending_input_sync(window, cx);
            });
        }

        let content = div()
            .id(("backups-scroll", self.section as usize))
            .size_full()
            .overflow_y_scrollbar()
            .child(
                kit::column()
                    .w_full()
                    .px(px(4.))
                    .when(self.restart_job.busy(), |el| {
                        el.child(kit::banner(
                            Tone::Warning,
                            None,
                            t!("settings.modals.backup.messages.restoreSuccess"),
                            None,
                            cx,
                        ))
                    })
                    .when(self.section != Section::Main && self.opened_from_main, |el| {
                        el.child(
                            kit::row().child(
                                kit::button("backup-back", Section::Main.title())
                                    .ghost()
                                    .icon(IconName::ArrowLeft)
                                    .disabled(self.is_global_busy())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.section = Section::Main;
                                        cx.notify();
                                    })),
                            ),
                        )
                    })
                    .child(match self.section {
                        Section::Main => kit::column()
                            .child(self.render_auto_backup_card(cx))
                            .child(self.render_manual_backup_card(cx)),
                        Section::History => self.render_history_card(cx),
                        Section::WebDav => self.render_webdav_card(cx),
                    }),
            );

        div()
            .relative()
            .size_full()
            .text_size(px(style::TEXT_MD))
            .text_color(cx.theme().foreground)
            .child(content)
            .when_some(self.pending_confirmation.clone(), |el, confirm| {
                el.child(self.render_confirmation_overlay(&confirm, window, cx))
            })
    }
}
