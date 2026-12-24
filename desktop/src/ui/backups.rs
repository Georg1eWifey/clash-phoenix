mod model;

use std::{path::PathBuf, time::Duration};

use chrono::Utc;
use gpui::{
    App, AppContext as _, Context, Div, Entity, Focusable as _, FontWeight, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, Render, SharedString, Styled as _, Subscription, Window, div,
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
    cmd,
    config::{Config, IVerge},
    ui::kit,
};

use self::model::{
    AutoBackupSnapshot, BackupRow, BackupSource, ConfirmAction, MAX_INTERVAL_HOURS, MIN_INTERVAL_HOURS,
    PendingConfirmation, VergeBackupSnapshot, WebDavFieldError, WebDavSnapshot, WebDavStatus, WebDavValidation,
    describe_webdav_failure, format_relative_time, format_template, pagination_bounds, parse_interval_hours,
    parse_local_rows, parse_webdav_rows, validate_webdav_credentials,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Section {
    Main,
    History,
    WebDav,
}

impl Section {
    pub(super) fn title(self) -> String {
        match self {
            Self::Main => kit::tr("settings.modals.backup.title", "Backup Setting"),
            Self::History => kit::tr("settings.modals.backup.history.title", "Backup history"),
            Self::WebDav => kit::tr("settings.modals.backup.webdav.title", "WebDAV settings"),
        }
    }
}

pub(crate) struct Backups {
    section: Section,
    opened_from_main: bool,
    auto_confirmed: AutoBackupSnapshot,
    auto_backup: AutoBackupSnapshot,
    auto_patching: bool,
    auto_patch_gen: u64,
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
    webdav_saving: bool,
    webdav_backing_up: bool,
    webdav_loading: bool,
    webdav_loaded: bool,
    webdav_rows: Vec<BackupRow>,
    webdav_list_gen: u64,

    local_creating: bool,
    local_importing: bool,
    local_exporting: Option<String>,
    local_loading: bool,
    local_error: Option<String>,
    local_rows: Vec<BackupRow>,
    local_list_gen: u64,
    /// The local backup folder and whether the user picked it.
    local_folder: Option<(PathBuf, bool)>,
    local_moving: bool,

    config_gen: u64,
    history_source: BackupSource,
    history_page: usize,
    pending_confirmation: Option<PendingConfirmation>,
    confirming: bool,
    restarting: bool,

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
        let webdav_username_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(kit::tr("settings.modals.backup.fields.username", "Username"))
        });
        let webdav_password_input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(kit::tr("shared.labels.password", "Password"))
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
            auto_patching: false,
            auto_patch_gen: 0,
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
            webdav_saving: false,
            webdav_backing_up: false,
            webdav_loading: false,
            webdav_loaded: false,
            webdav_rows: Vec::new(),
            webdav_list_gen: 0,

            local_creating: false,
            local_importing: false,
            local_exporting: None,
            local_loading: false,
            local_error: None,
            local_rows: Vec::new(),
            local_list_gen: 0,
            local_folder: None,
            local_moving: false,

            config_gen: 0,
            history_source: BackupSource::Local,
            history_page: 0,
            pending_confirmation: None,
            confirming: false,
            restarting: false,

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
        if !self.confirming {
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
            && !self.webdav_loading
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
                if self.webdav_dirty && !self.webdav_saving && !self.is_global_busy() {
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

    const fn is_global_busy(&self) -> bool {
        self.restarting || self.confirming
    }

    const fn is_local_busy(&self) -> bool {
        self.is_global_busy()
            || self.local_creating
            || self.local_importing
            || self.local_moving
            || self.local_exporting.is_some()
    }

    const fn is_webdav_busy(&self) -> bool {
        self.is_global_busy() || self.webdav_saving || self.webdav_backing_up || self.webdav_loading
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

    fn load_config(&mut self, cx: &Context<Self>) {
        self.config_gen = self.config_gen.wrapping_add(1);
        let generation = self.config_gen;
        kit::run(
            cx,
            Box::pin(async move {
                let verge = Config::verge().await.latest_arc();
                Ok::<_, anyhow::Error>(VergeBackupSnapshot::from_verge(&verge))
            }),
            move |this, result, cx| {
                if generation != this.config_gen {
                    return;
                }
                let Ok(snapshot) = result else {
                    return;
                };
                this.apply_loaded_config(snapshot, cx);
            },
        );
    }

    fn apply_loaded_config(&mut self, snapshot: VergeBackupSnapshot, cx: &App) {
        if !self.auto_patching {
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

        if !self.webdav_saving {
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
        self.webdav_list_gen = self.webdav_list_gen.wrapping_add(1);
        self.webdav_loading = false;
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

    fn load_local_backups(&mut self, cx: &Context<Self>) {
        self.local_list_gen = self.local_list_gen.wrapping_add(1);
        let generation = self.local_list_gen;
        self.local_loading = true;
        self.local_error = None;
        let unknown_platform = kit::tr("settings.modals.backup.history.unknownPlatform", "unknown");
        let unknown_time = kit::tr("settings.modals.backup.history.unknownTime", "Unknown time");

        kit::run(
            cx,
            Box::pin(async move {
                let folder = cmd::local_backup_folder().await.ok();
                let rows = cmd::list_local_backup()
                    .await
                    .map(|items| parse_local_rows(items, &unknown_platform, &unknown_time))
                    .map_err(anyhow::Error::from);
                Ok((folder, rows))
            }),
            move |this, result, _cx| {
                if generation != this.local_list_gen {
                    return;
                }
                this.local_loading = false;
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
            kit::error(kit::tr(
                "settings.modals.backup.messages.saveBeforeRemote",
                "Save WebDAV credentials before refreshing remote backups",
            ));
            return;
        }
        if !self.saved_webdav.is_configured() {
            self.webdav_status = WebDavStatus::Unconfigured;
            self.webdav_loaded = false;
            self.webdav_rows.clear();
            self.webdav_error = Some(kit::tr(
                "settings.modals.backup.manual.webdav",
                "Upload a snapshot to your WebDAV server once credentials are set.",
            ));
            cx.notify();
            return;
        }

        self.webdav_list_gen = self.webdav_list_gen.wrapping_add(1);
        let generation = self.webdav_list_gen;
        let expected_sig = self.saved_webdav_signature.clone();
        self.webdav_loading = true;
        self.webdav_error = None;

        let unknown_platform = kit::tr("settings.modals.backup.history.unknownPlatform", "unknown");
        let unknown_time = kit::tr("settings.modals.backup.history.unknownTime", "Unknown time");

        kit::run(
            cx,
            Box::pin(async move {
                let items = cmd::list_webdav_backup().await.map_err(anyhow::Error::from)?;
                Ok(parse_webdav_rows(items, &unknown_platform, &unknown_time))
            }),
            move |this, result, _cx| {
                if generation != this.webdav_list_gen || expected_sig != this.saved_webdav_signature {
                    return;
                }
                this.webdav_loading = false;
                match result {
                    Ok(rows) => {
                        this.webdav_rows = rows;
                        this.webdav_loaded = true;
                        this.webdav_status = WebDavStatus::Ready;
                        this.webdav_error = None;
                        this.clamp_history_page();
                        if notify_success {
                            kit::notice(kit::tr(
                                "settings.modals.backup.messages.webdavRefreshSuccess",
                                "WebDAV refresh succeeded",
                            ));
                        }
                    }
                    Err(err) => {
                        let detail = describe_webdav_failure(&err);
                        this.webdav_rows.clear();
                        this.webdav_loaded = true;
                        this.webdav_status = WebDavStatus::Failed;
                        this.webdav_error = Some(detail.clone());
                        this.clamp_history_page();
                        let msg = format_template(
                            &kit::tr(
                                "settings.modals.backup.messages.webdavRefreshFailed",
                                "WebDAV refresh failed: {{error}}",
                            ),
                            &[("{{error}}", &detail)],
                        );
                        kit::error(msg);
                    }
                }
            },
        );
    }

    fn toggle_auto_schedule(&mut self, checked: bool, cx: &mut Context<Self>) {
        if self.auto_patching || self.is_global_busy() {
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
        if self.auto_patching || self.is_global_busy() {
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
        if self.auto_patching || self.is_global_busy() || !self.auto_backup.schedule_enabled {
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
        self.auto_patch_gen = self.auto_patch_gen.wrapping_add(1);
        let generation = self.auto_patch_gen;
        self.auto_patching = true;
        self.auto_backup = next;
        self.config_gen = self.config_gen.wrapping_add(1);
        cx.notify();

        kit::run(
            cx,
            Box::pin(async move { cmd::patch_verge_config(payload).await.map_err(anyhow::Error::from) }),
            move |this, result, _cx| {
                if generation != this.auto_patch_gen {
                    return;
                }
                this.auto_patching = false;
                match result {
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
                }
            },
        );
    }

    fn focus_webdav_error(&mut self, err: WebDavFieldError, window: &mut Window, cx: &mut Context<Self>) {
        let message = match err {
            WebDavFieldError::UrlRequired => {
                self.webdav_url_input.read(cx).focus_handle(cx).focus(window, cx);
                kit::tr(
                    "settings.modals.backup.messages.webdavUrlRequired",
                    "WebDAV URL cannot be empty",
                )
            }
            WebDavFieldError::InvalidUrl => {
                self.webdav_url_input.read(cx).focus_handle(cx).focus(window, cx);
                kit::tr(
                    "settings.modals.backup.messages.invalidWebdavUrl",
                    "Invalid WebDAV URL format",
                )
            }
            WebDavFieldError::UsernameRequired => {
                self.webdav_username_input.read(cx).focus_handle(cx).focus(window, cx);
                kit::tr(
                    "settings.modals.backup.messages.usernameRequired",
                    "Username cannot be empty",
                )
            }
            WebDavFieldError::PasswordRequired => {
                self.webdav_password_input.read(cx).focus_handle(cx).focus(window, cx);
                kit::tr(
                    "settings.modals.backup.messages.passwordRequired",
                    "Password cannot be empty",
                )
            }
        };
        self.webdav_error = Some(message.clone());
        kit::error(message);
        cx.notify();
    }

    fn save_webdav(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.webdav_saving || self.is_global_busy() {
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

        self.webdav_saving = true;
        self.webdav_error = None;
        self.config_gen = self.config_gen.wrapping_add(1);
        let payload = next_saved.clone();
        cx.notify();

        kit::run(
            cx,
            Box::pin(async move {
                cmd::save_webdav_config(
                    payload.url,
                    payload.username,
                    payload.password,
                    payload.accept_invalid_certs,
                )
                .await
                .map_err(anyhow::Error::from)
            }),
            move |this, result, _cx| {
                this.webdav_saving = false;
                match result {
                    Ok(()) => {
                        this.saved_webdav = next_saved.clone();
                        this.saved_webdav_signature = next_saved.signature();
                        this.webdav_dirty = false;
                        this.pending_webdav_sync = Some(next_saved);
                        this.reset_webdav_remote_state();
                        kit::notice(kit::tr(
                            "settings.modals.backup.messages.webdavConfigSaved",
                            "WebDAV configuration saved successfully",
                        ));
                    }
                    Err(err) => {
                        let detail = err.to_string();
                        this.webdav_error = Some(detail.clone());
                        let msg = format_template(
                            &kit::tr(
                                "settings.modals.backup.messages.webdavConfigSaveFailed",
                                "Failed to save WebDAV configuration: {{error}}",
                            ),
                            &[("{{error}}", &detail)],
                        );
                        kit::error(msg);
                    }
                }
            },
        );
    }

    fn discard_webdav_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.webdav_saving {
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

    fn create_local_backup(&mut self, cx: &mut Context<Self>) {
        if self.is_local_busy() {
            return;
        }
        self.local_creating = true;
        cx.notify();

        kit::run(
            cx,
            Box::pin(async move { cmd::create_local_backup().await.map_err(anyhow::Error::from) }),
            |this, result, cx| {
                this.local_creating = false;
                match result {
                    Ok(()) => {
                        kit::notice(kit::tr(
                            "settings.modals.backup.messages.localBackupCreated",
                            "Local backup created successfully",
                        ));
                        this.show_history(BackupSource::Local, cx);
                        this.load_local_backups(cx);
                    }
                    Err(err) => {
                        let base = kit::tr(
                            "settings.modals.backup.messages.localBackupFailed",
                            "Local backup failed",
                        );
                        kit::error(format!("{base}: {err}"));
                    }
                }
            },
        );
    }

    fn import_local_backup(&mut self, cx: &mut Context<Self>) {
        if self.is_local_busy() {
            return;
        }
        self.local_importing = true;
        cx.notify();

        kit::run(
            cx,
            Box::pin(async move {
                let Some(handle) = rfd::AsyncFileDialog::new()
                    .add_filter("Backup File", &["zip"])
                    .pick_file()
                    .await
                else {
                    return Ok(None);
                };
                let path = handle.path().to_string_lossy().into_owned();
                let imported = cmd::import_local_backup(path).await.map_err(anyhow::Error::from)?;
                Ok(Some(imported))
            }),
            |this, result, cx| {
                this.local_importing = false;
                match result {
                    Ok(Some(_)) => {
                        kit::notice(kit::tr(
                            "settings.modals.backup.messages.localBackupImported",
                            "Local backup imported successfully",
                        ));
                        this.show_history(BackupSource::Local, cx);
                        this.load_local_backups(cx);
                    }
                    Ok(None) => {}
                    Err(err) => {
                        let detail = err.to_string();
                        let msg = format_template(
                            &kit::tr(
                                "settings.modals.backup.messages.localBackupImportFailed",
                                "Failed to import local backup: {{error}}",
                            ),
                            &[("{{error}}", &detail)],
                        );
                        kit::error(msg);
                    }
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
                cmd::export_local_backup(filename, dest)
                    .await
                    .map_err(anyhow::Error::from)?;
                Ok(true)
            }),
            |this, result, _cx| {
                this.local_exporting = None;
                match result {
                    Ok(true) => {
                        kit::notice(kit::tr(
                            "settings.modals.backup.messages.localBackupExported",
                            "Local backup exported successfully",
                        ));
                    }
                    Ok(false) => {}
                    Err(err) => {
                        let base = kit::tr(
                            "settings.modals.backup.messages.localBackupExportFailed",
                            "Failed to export local backup",
                        );
                        kit::error(format!("{base}: {err}"));
                    }
                }
            },
        );
    }

    /// `pick` asks for a folder first; otherwise backups return to the default one.
    fn change_backup_folder(&mut self, pick: bool, cx: &mut Context<Self>) {
        if self.is_local_busy() {
            return;
        }
        self.local_moving = true;
        cx.notify();

        kit::run(
            cx,
            Box::pin(async move {
                let dir = if pick {
                    let Some(folder) = rfd::AsyncFileDialog::new().pick_folder().await else {
                        return Ok(false);
                    };
                    let path = folder.path().to_str().map(str::to_owned);
                    Some(path.ok_or_else(|| anyhow::anyhow!("The folder path is not valid Unicode"))?)
                } else {
                    None
                };
                cmd::set_local_backup_dir(dir).await.map_err(anyhow::Error::from)?;
                Ok(true)
            }),
            |this, result, cx| {
                this.local_moving = false;
                match result {
                    Ok(true) => {
                        this.history_page = 0;
                        this.load_local_backups(cx);
                    }
                    Ok(false) => {}
                    Err(err) => kit::error(err),
                }
            },
        );
    }

    fn open_backup_folder(cx: &Context<Self>) {
        kit::run(
            cx,
            Box::pin(async move { cmd::open_local_backup_folder().await.map_err(anyhow::Error::from) }),
            |_, result, _| {
                if let Err(err) = result {
                    kit::error(err);
                }
            },
        );
    }

    fn create_webdav_backup(&mut self, cx: &mut Context<Self>) {
        if self.is_webdav_busy() || self.webdav_dirty {
            return;
        }
        if !self.saved_webdav.is_configured() {
            self.webdav_status = WebDavStatus::Unconfigured;
            self.webdav_error = Some(kit::tr(
                "settings.modals.backup.manual.webdav",
                "Upload a snapshot to your WebDAV server once credentials are set.",
            ));
            cx.notify();
            return;
        }

        let expected_sig = self.saved_webdav_signature.clone();
        self.webdav_backing_up = true;
        self.webdav_error = None;
        cx.notify();

        kit::run(
            cx,
            Box::pin(async move { cmd::create_webdav_backup().await.map_err(anyhow::Error::from) }),
            move |this, result, cx| {
                this.webdav_backing_up = false;
                if expected_sig != this.saved_webdav_signature {
                    return;
                }
                match result {
                    Ok(()) => {
                        this.webdav_status = WebDavStatus::Ready;
                        this.webdav_error = None;
                        kit::notice(kit::tr(
                            "settings.modals.backup.messages.backupCreated",
                            "Backup created successfully",
                        ));
                        this.section = Section::History;
                        this.history_source = BackupSource::WebDav;
                        this.history_page = 0;
                        this.load_webdav_backups(false, cx);
                    }
                    Err(err) => {
                        let detail = describe_webdav_failure(&err);
                        this.webdav_status = WebDavStatus::Failed;
                        this.webdav_error = Some(detail.clone());
                        let msg = format_template(
                            &kit::tr(
                                "settings.modals.backup.messages.backupFailed",
                                "Backup failed: {{error}}",
                            ),
                            &[("{{error}}", &detail)],
                        );
                        kit::error(msg);
                    }
                }
            },
        );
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
        if self.confirming {
            return;
        }
        self.pending_confirmation = None;
        cx.notify();
    }

    fn execute_confirm(&mut self, cx: &mut Context<Self>) {
        if self.confirming || self.restarting {
            return;
        }
        let Some(confirm) = self.pending_confirmation.clone() else {
            return;
        };

        self.confirming = true;
        let expected_sig = self.saved_webdav_signature.clone();
        let confirm_for_done = confirm.clone();
        cx.notify();

        kit::run(
            cx,
            Box::pin(async move {
                match (confirm.action, confirm.source) {
                    (ConfirmAction::Delete, BackupSource::Local) => cmd::delete_local_backup(confirm.filename).await,
                    (ConfirmAction::Delete, BackupSource::WebDav) => cmd::delete_webdav_backup(confirm.filename).await,
                    (ConfirmAction::Restore, BackupSource::Local) => cmd::restore_local_backup(confirm.filename).await,
                    (ConfirmAction::Restore, BackupSource::WebDav) => {
                        cmd::restore_webdav_backup(confirm.filename).await
                    }
                }
                .map_err(anyhow::Error::from)
            }),
            move |this, result, cx| {
                this.confirming = false;
                match result {
                    Ok(()) => {
                        this.pending_confirmation = None;
                        this.on_confirm_success(confirm_for_done, &expected_sig, cx);
                    }
                    Err(err) => {
                        kit::error(describe_webdav_failure(&err));
                    }
                }
            },
        );
    }

    fn on_confirm_success(&mut self, confirm: PendingConfirmation, expected_sig: &str, cx: &Context<Self>) {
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
                kit::notice(kit::tr(
                    "settings.modals.backup.messages.restoreSuccess",
                    "Restore Success, App will restart in 1s",
                ));
                self.schedule_restart(cx);
            }
        }
    }

    fn schedule_restart(&mut self, cx: &Context<Self>) {
        self.restarting = true;
        kit::run(
            cx,
            Box::pin(async move {
                tokio::time::sleep(Duration::from_secs(1)).await;
                cmd::restart_app().await.map_err(anyhow::Error::from)
            }),
            |this, result, _cx| {
                if let Err(err) = result {
                    this.restarting = false;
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

    fn history_summary(&self) -> String {
        if self.history_source == BackupSource::WebDav {
            if !self.saved_webdav.is_configured() {
                return kit::tr(
                    "settings.modals.backup.manual.webdav",
                    "Upload a snapshot to your WebDAV server once credentials are set.",
                );
            }
            if !self.webdav_loaded {
                return kit::tr(
                    "settings.modals.backup.history.loadHint",
                    "Click Refresh to load remote WebDAV backups.",
                );
            }
            if self.webdav_status == WebDavStatus::Failed {
                return self.webdav_error.clone().unwrap_or_else(|| {
                    kit::tr(
                        "settings.modals.backup.manual.webdav",
                        "Upload a snapshot to your WebDAV server once credentials are set.",
                    )
                });
            }
        }

        let rows = self.active_rows();
        let Some(latest) = rows.first() else {
            return kit::tr("settings.modals.backup.history.empty", "No backups available");
        };
        let recent = latest.backup_time.map_or_else(
            || latest.display_time.clone(),
            |dt| format_relative_time(dt, Utc::now()),
        );
        format_template(
            &kit::tr(
                "settings.modals.backup.history.summary",
                "{{count}} backups • latest {{recent}}",
            ),
            &[("{{count}}", &rows.len().to_string()), ("{{recent}}", &recent)],
        )
    }

    fn render_auto_backup_card(&self, cx: &Context<Self>) -> Div {
        let controls_disabled = self.auto_patching || self.is_global_busy();
        let interval_disabled = self.is_global_busy() || !self.auto_backup.schedule_enabled;
        let border = cx.theme().border;

        let schedule_row = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_4()
            .pb_3()
            .border_b_1()
            .border_color(border)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .min_w_0()
                    .child(div().font_weight(FontWeight::MEDIUM).child(kit::tr(
                        "settings.modals.backup.auto.scheduleLabel",
                        "Enable scheduled backup",
                    )))
                    .child(kit::muted(
                        kit::tr(
                            "settings.modals.backup.auto.scheduleHelper",
                            "Create local backups in the background at the configured interval.",
                        ),
                        cx,
                    )),
            )
            .child(
                Switch::new("backups-auto-schedule")
                    .small()
                    .checked(self.auto_backup.schedule_enabled)
                    .disabled(controls_disabled)
                    .on_change(cx.listener(|this, checked: &bool, _window, cx| {
                        this.toggle_auto_schedule(*checked, cx);
                    })),
            );

        let interval_row = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_4()
            .py_3()
            .border_b_1()
            .border_color(border)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .min_w_0()
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .child(kit::tr("settings.modals.backup.auto.intervalLabel", "Backup frequency")),
                    )
                    .child(kit::muted(
                        format!(
                            "{MIN_INTERVAL_HOURS}–{MAX_INTERVAL_HOURS} {}",
                            kit::tr("shared.units.hours", "hrs")
                        ),
                        cx,
                    )),
            )
            .child(
                kit::row()
                    .flex_shrink_0()
                    .child(
                        div()
                            .w(px(110.))
                            .child(Input::new(&self.interval_input).small().disabled(interval_disabled)),
                    )
                    .child(kit::muted(kit::tr("shared.units.hours", "hrs"), cx)),
            );

        let change_row = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_4()
            .pt_3()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .min_w_0()
                    .child(div().font_weight(FontWeight::MEDIUM).child(kit::tr(
                        "settings.modals.backup.auto.changeLabel",
                        "Backup on critical changes",
                    )))
                    .child(kit::muted(
                        kit::tr(
                            "settings.modals.backup.auto.changeHelper",
                            "Automatically backup when Global Extend Config/Script changes.",
                        ),
                        cx,
                    )),
            )
            .child(
                Switch::new("backups-auto-on-change")
                    .small()
                    .checked(self.auto_backup.on_change)
                    .disabled(controls_disabled)
                    .on_change(cx.listener(|this, checked: &bool, _window, cx| {
                        this.toggle_auto_on_change(*checked, cx);
                    })),
            );

        kit::card(cx)
            .child(kit::heading(kit::tr(
                "settings.modals.backup.auto.title",
                "Automatic backup",
            )))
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
        let history = kit::tr("settings.modals.backup.actions.viewHistory", "View History");
        let backup = kit::tr("settings.modals.backup.actions.backup", "Backup");
        kit::card(cx)
            .child(kit::heading(kit::tr(
                "settings.modals.backup.manual.title",
                "Manual backup",
            )))
            .child(
                kit::column()
                    .gap_1()
                    .child(kit::tr("settings.modals.backup.tabs.local", "Local backup"))
                    .child(kit::muted(
                        kit::tr(
                            "settings.modals.backup.manual.local",
                            "Creates a snapshot on this device.",
                        ),
                        cx,
                    ))
                    .child(
                        kit::row()
                            .flex_wrap()
                            .child(
                                kit::button("backups-local-create", backup.clone())
                                    .primary()
                                    .loading(self.local_creating)
                                    .disabled(local_busy)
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
                                    kit::tr("settings.modals.backup.actions.importBackup", "Import Backup"),
                                )
                                .ghost()
                                .loading(self.local_importing)
                                .disabled(local_busy)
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
                            .child(kit::tr("settings.modals.backup.tabs.webdav", "WebDAV backup"))
                            .child(self.render_webdav_status_badge(cx)),
                    )
                    .child(kit::muted(
                        kit::tr(
                            "settings.modals.backup.manual.webdav",
                            "Upload a snapshot to your WebDAV server.",
                        ),
                        cx,
                    ))
                    .child(
                        kit::row()
                            .flex_wrap()
                            .child(
                                kit::button("backups-remote-create", backup)
                                    .primary()
                                    .loading(self.webdav_backing_up)
                                    .disabled(remote_busy)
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
                                    kit::tr("settings.modals.backup.manual.configureWebdav", "Configure WebDAV"),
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
                kit::tr("settings.modals.backup.webdav.unconfigured", "Not configured"),
                cx.theme().muted_foreground,
            ),
            WebDavStatus::Unknown => (
                kit::tr("settings.modals.backup.webdav.unchecked", "Not checked"),
                cx.theme().info,
            ),
            WebDavStatus::Ready => (
                kit::tr("settings.modals.backup.webdav.ready", "Connected"),
                cx.theme().success,
            ),
            WebDavStatus::Failed => (
                kit::tr("settings.modals.backup.webdav.failed", "Connection failed"),
                cx.theme().danger,
            ),
        };

        div()
            .px_2()
            .py_0p5()
            .rounded(px(999.))
            .border_1()
            .border_color(color.opacity(0.35))
            .bg(color.opacity(0.12))
            .text_size(px(11.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(color)
            .child(label)
    }

    fn render_webdav_card(&self, cx: &Context<Self>) -> Div {
        let fields_disabled = self.webdav_saving || self.is_global_busy();
        let save_disabled = !self.webdav_dirty || fields_disabled;
        let remote_disabled = self.is_webdav_busy() || self.webdav_dirty || !self.saved_webdav.is_configured();

        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .min_w_0()
                    .child(kit::heading(kit::tr(
                        "settings.modals.backup.webdav.title",
                        "WebDAV settings",
                    )))
                    .child(kit::muted(
                        kit::tr(
                            "settings.modals.backup.manual.webdav",
                            "Upload a snapshot to your WebDAV server once credentials are set.",
                        ),
                        cx,
                    )),
            )
            .child(self.render_webdav_status_badge(cx));

        let url_field = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(kit::muted(
                kit::tr("settings.modals.backup.fields.webdavUrl", "WebDAV Server URL"),
                cx,
            ))
            .child(Input::new(&self.webdav_url_input).small().disabled(fields_disabled));

        let credentials_row = div()
            .flex()
            .gap_3()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(kit::muted(
                        kit::tr("settings.modals.backup.fields.username", "Username"),
                        cx,
                    ))
                    .child(
                        Input::new(&self.webdav_username_input)
                            .small()
                            .disabled(fields_disabled),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(kit::muted(kit::tr("shared.labels.password", "Password"), cx))
                    .child(
                        Input::new(&self.webdav_password_input)
                            .small()
                            .mask_toggle()
                            .disabled(fields_disabled),
                    ),
            );

        let certificates_row = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_4()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .min_w_0()
                    .child(div().font_weight(FontWeight::MEDIUM).child(kit::tr(
                        "settings.modals.backup.webdav.acceptInvalidCerts",
                        "Allow invalid certificates",
                    )))
                    .child(kit::muted(
                        kit::tr(
                            "settings.modals.backup.webdav.acceptInvalidCertsHelper",
                            "Only for a server you trust, such as a home server with a self-signed certificate.",
                        ),
                        cx,
                    )),
            )
            .child(
                Switch::new("backups-webdav-invalid-certs")
                    .small()
                    .checked(self.webdav_accept_invalid_certs)
                    .disabled(fields_disabled)
                    .on_change(cx.listener(|this, checked: &bool, _window, cx| {
                        this.webdav_accept_invalid_certs = *checked;
                        this.recompute_webdav_dirty(cx);
                        this.webdav_error = None;
                        cx.notify();
                    })),
            );

        let error_banner = self.webdav_error.as_ref().map(|message| {
            let danger = cx.theme().danger;
            div()
                .px_3()
                .py_2()
                .rounded(px(8.))
                .border_1()
                .border_color(danger.opacity(0.35))
                .bg(danger.opacity(0.1))
                .text_size(px(12.))
                .text_color(danger)
                .child(message.clone())
        });

        let actions = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .flex_wrap()
            .child(
                kit::row()
                    .flex_wrap()
                    .child(
                        kit::button("backups-webdav-save", kit::tr("shared.actions.save", "Save"))
                            .primary()
                            .loading(self.webdav_saving)
                            .disabled(save_disabled)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.save_webdav(window, cx);
                            })),
                    )
                    .when(self.webdav_dirty, |el| {
                        el.child(
                            kit::button("backups-webdav-discard", kit::tr("shared.actions.cancel", "Cancel"))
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
                        kit::button(
                            "backups-webdav-backup",
                            kit::tr("settings.modals.backup.actions.backup", "Backup"),
                        )
                        .primary()
                        .loading(self.webdav_backing_up)
                        .disabled(remote_disabled)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.create_webdav_backup(cx);
                        })),
                    )
                    .child(
                        kit::button("backups-webdav-refresh", kit::tr("shared.actions.refresh", "Refresh"))
                            .outline()
                            .icon(IconName::RefreshCw)
                            .loading(self.webdav_loading)
                            .disabled(remote_disabled)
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
            .when_some(error_banner, |el, banner| el.child(banner))
            .when(self.webdav_dirty, |el| {
                el.child(kit::muted(
                    kit::tr(
                        "settings.modals.backup.webdav.unsavedHint",
                        "Save changes before backing up or refreshing WebDAV. Clear all fields and save to remove credentials.",
                    ),
                    cx,
                ))
            })
            .child(actions)
    }

    fn render_history_card(&self, cx: &Context<Self>) -> Div {
        let is_local = self.history_source == BackupSource::Local;
        let selected_index = usize::from(!is_local);
        let busy = if is_local {
            self.is_local_busy() || self.local_loading
        } else {
            self.is_webdav_busy()
        };
        let rows = self.active_rows();
        let (current_page, page_count, start, end) = pagination_bounds(rows.len(), self.history_page);
        let visible_rows = &rows[start..end];

        let refresh_disabled = if is_local {
            busy
        } else {
            busy || self.webdav_dirty || !self.saved_webdav.is_configured()
        };

        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .flex_wrap()
            .child(kit::heading(kit::tr(
                "settings.modals.backup.history.title",
                "Backup history",
            )))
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
                                    .label(kit::tr("settings.modals.backup.tabs.local", "Local backup"))
                                    .disabled(self.is_global_busy()),
                            )
                            .child(
                                Tab::new()
                                    .label(kit::tr("settings.modals.backup.tabs.webdav", "WebDAV backup"))
                                    .disabled(self.is_global_busy()),
                            ),
                    )
                    .child(
                        kit::button("backups-history-refresh", kit::tr("shared.actions.refresh", "Refresh"))
                            .outline()
                            .icon(IconName::RefreshCw)
                            .loading(if is_local {
                                self.local_loading
                            } else {
                                self.webdav_loading
                            })
                            .disabled(refresh_disabled)
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.history_source == BackupSource::Local {
                                    this.load_local_backups(cx);
                                } else {
                                    this.load_webdav_backups(true, cx);
                                }
                            })),
                    ),
            );

        let local_error_banner = if is_local {
            self.local_error.as_ref().map(|message| {
                let danger = cx.theme().danger;
                div()
                    .px_3()
                    .py_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(danger.opacity(0.35))
                    .bg(danger.opacity(0.1))
                    .text_size(px(12.))
                    .text_color(danger)
                    .child(message.clone())
            })
        } else {
            None
        };

        let list_body = if visible_rows.is_empty() {
            self.render_history_empty(is_local, cx)
        } else {
            let border = cx.theme().border;
            div()
                .flex()
                .flex_col()
                .rounded(px(8.))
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
            .when_some(local_error_banner, |el, banner| el.child(banner))
            .child(list_body)
            .when(page_count > 1, |el| {
                el.child(self.render_pagination(current_page, page_count, busy, cx))
            })
    }

    fn render_backup_folder(&self, cx: &Context<Self>) -> Div {
        let busy = self.is_local_busy() || self.local_loading;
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
                    .child(kit::tr("settings.modals.backup.folder.title", "Backup folder")),
            )
            // A long path wraps instead of widening the card.
            .child(div().w_full().min_w_0().child(path))
            .child(kit::muted(
                kit::tr(
                    "settings.modals.backup.folder.hint",
                    "Changing the folder does not move existing backups.",
                ),
                cx,
            ))
            .child(
                kit::row()
                    .flex_wrap()
                    .child(
                        kit::button(
                            "backups-folder-change",
                            kit::tr("settings.modals.backup.folder.change", "Change…"),
                        )
                        .outline()
                        .loading(self.local_moving)
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, _, cx| this.change_backup_folder(true, cx))),
                    )
                    .child(
                        kit::button(
                            "backups-folder-open",
                            kit::tr("settings.modals.backup.folder.open", "Open"),
                        )
                        .ghost()
                        .disabled(busy)
                        .on_click(cx.listener(|_, _, _, cx| Self::open_backup_folder(cx))),
                    )
                    .when(picked, |el| {
                        el.child(
                            kit::button(
                                "backups-folder-default",
                                kit::tr("settings.modals.backup.folder.useDefault", "Use default"),
                            )
                            .ghost()
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, _, cx| this.change_backup_folder(false, cx))),
                        )
                    }),
            )
    }

    fn render_history_empty(&self, is_local: bool, cx: &Context<Self>) -> Div {
        let mut container = div()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_2()
            .py_6()
            .px_4()
            .rounded(px(8.))
            .border_1()
            .border_color(cx.theme().border);

        if is_local {
            if self.local_loading {
                container = container.child(kit::muted(kit::tr("shared.statuses.loading", "Loading..."), cx));
            } else {
                container = container.child(kit::muted(
                    kit::tr("settings.modals.backup.history.empty", "No backups available"),
                    cx,
                ));
            }
            return container;
        }

        if self.webdav_loading {
            return container.child(kit::muted(kit::tr("shared.statuses.loading", "Loading..."), cx));
        }

        if !self.saved_webdav.is_configured() {
            return container.child(kit::muted(
                kit::tr(
                    "settings.modals.backup.manual.webdav",
                    "Upload a snapshot to your WebDAV server once credentials are set.",
                ),
                cx,
            ));
        }

        if !self.webdav_loaded {
            return container
                .child(kit::muted(
                    kit::tr(
                        "settings.modals.backup.history.loadHint",
                        "Click Refresh to load remote WebDAV backups.",
                    ),
                    cx,
                ))
                .child(
                    kit::button("backups-webdav-load", kit::tr("shared.actions.refresh", "Refresh"))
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
                .child(kit::muted(
                    kit::tr("settings.modals.backup.webdav.failed", "Connection failed"),
                    cx,
                ))
                .child(
                    kit::button("backups-webdav-retry", kit::tr("shared.actions.retry", "Retry"))
                        .outline()
                        .disabled(self.webdav_dirty || self.is_webdav_busy())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.load_webdav_backups(true, cx);
                        })),
                );
        }

        container.child(kit::muted(
            kit::tr("settings.modals.backup.history.empty", "No backups available"),
            cx,
        ))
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

        div()
            .flex()
            .items_center()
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
                                kit::tr("settings.modals.backup.actions.export", "Export"),
                            )
                            .ghost()
                            .loading(is_exporting)
                            .disabled(busy)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.export_local_backup(filename_export.clone(), cx);
                            })),
                        )
                    })
                    .child(
                        kit::button(
                            SharedString::from(format!("backups-row-restore-{idx}")),
                            kit::tr("settings.modals.backup.actions.restore", "Restore"),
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
                            kit::tr("shared.actions.delete", "Delete"),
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
        div()
            .flex()
            .items_center()
            .justify_end()
            .gap_2()
            .child(kit::muted(format!("{} / {page_count}", current_page + 1), cx))
            .child(
                kit::button("backups-page-prev", kit::tr("shared.actions.previous", "Previous"))
                    .ghost()
                    .icon(IconName::ChevronLeft)
                    .disabled(busy || current_page == 0)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.history_page = current_page.saturating_sub(1);
                        cx.notify();
                    })),
            )
            .child(
                kit::button("backups-page-next", kit::tr("shared.actions.next", "Next"))
                    .ghost()
                    .icon(IconName::ChevronRight)
                    .disabled(busy || current_page + 1 >= page_count)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.history_page = (current_page + 1).min(page_count.saturating_sub(1));
                        cx.notify();
                    })),
            )
    }

    fn render_confirmation_overlay(&self, confirm: &PendingConfirmation, cx: &Context<Self>) -> impl IntoElement {
        let is_delete = confirm.action == ConfirmAction::Delete;
        let title = if is_delete {
            kit::tr("settings.modals.backup.actions.deleteBackup", "Delete Backup")
        } else {
            kit::tr("settings.modals.backup.actions.restoreBackup", "Restore Backup")
        };
        let message = if is_delete {
            kit::tr(
                "settings.modals.backup.messages.confirmDelete",
                "Confirm to delete this backup file?",
            )
        } else {
            kit::tr(
                "settings.modals.backup.messages.confirmRestore",
                "Confirm to restore this backup file?",
            )
        };
        let confirm_btn = kit::button("backups-confirm-ok", kit::tr("shared.actions.confirm", "Confirm"))
            .loading(self.confirming)
            .disabled(self.confirming)
            .on_click(cx.listener(|this, _, _, cx| {
                this.execute_confirm(cx);
            }));
        let confirm_btn = if is_delete {
            confirm_btn.danger()
        } else {
            confirm_btn.primary()
        };
        let overlay = cx.theme().overlay;
        let border = cx.theme().border;
        let background = cx.theme().background;
        let muted_bg = cx.theme().muted;
        let muted_fg = cx.theme().muted_foreground;

        div()
            .id("backups-confirm-backdrop")
            .absolute()
            .inset_0()
            .bg(overlay)
            .flex()
            .items_center()
            .justify_center()
            .p_4()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.cancel_confirm(cx);
                }),
            )
            .child(
                div()
                    .id("backups-confirm-card")
                    .w(px(420.))
                    .max_w_full()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_5()
                    .rounded(px(12.))
                    .border_1()
                    .border_color(border)
                    .bg(background)
                    .shadow_lg()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .child(kit::heading(title))
                    .child(div().text_size(px(13.)).child(message))
                    .child(
                        div()
                            .px_3()
                            .py_2()
                            .rounded(px(8.))
                            .border_1()
                            .border_color(border)
                            .bg(muted_bg)
                            .text_size(px(12.))
                            .text_color(muted_fg)
                            .child(confirm.filename.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap_2()
                            .pt_1()
                            .child(
                                kit::button("backups-confirm-cancel", kit::tr("shared.actions.cancel", "Cancel"))
                                    .ghost()
                                    .disabled(self.confirming)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.cancel_confirm(cx);
                                    })),
                            )
                            .child(confirm_btn),
                    ),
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
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .px(px(4.))
                    .when(self.restarting, |el| {
                        let warning = cx.theme().warning;
                        el.child(
                            div()
                                .px_3()
                                .py_2()
                                .rounded(px(8.))
                                .border_1()
                                .border_color(warning.opacity(0.35))
                                .bg(warning.opacity(0.12))
                                .text_size(px(12.))
                                .text_color(warning)
                                .child(kit::tr(
                                    "settings.modals.backup.messages.restoreSuccess",
                                    "Restore Success, App will restart in 1s",
                                )),
                        )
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
            .text_size(px(13.))
            .text_color(cx.theme().foreground)
            .child(content)
            .when_some(self.pending_confirmation.clone(), |el, confirm| {
                el.child(self.render_confirmation_overlay(&confirm, cx))
            })
    }
}
