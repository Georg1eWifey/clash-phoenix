mod backups;
pub(crate) mod brand;
mod caption;
mod connections;
mod core_settings;
mod finder;
mod format;
mod home;
mod home_cards;
pub(crate) mod kit;
mod locale;
mod logs;
mod motion;
mod network_settings;
mod pane;
mod pointer;
mod preferences;
mod problem;
mod profiles;
mod proxies;
mod proxy_source;
use proxy_source::ProxySource;
mod quick_rule;
mod rules;
mod search;
mod settings;
mod state;
mod streams;
use phoenix_logging::{Type, logging};
pub(crate) use state::Store;
mod style;
pub(crate) use style::{apply_fallback_fonts, install_fonts};
mod unlock;
mod verge_import;
mod wheel;

use crate::{
    config::{Config, IProfiles, IVerge},
    core::{
        CoreManager, SilentUpdater,
        manager::RunningMode,
        notification::{self, FrontendEvent},
        notify::NoticeStatus,
        runstate::{RUN_STATE, RunStateView},
        service,
    },
    desktop, feat,
    utils::{resolve, window_manager::WindowManager},
};
use gpui::{
    AppContext as _, Context, Div, Entity, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, StatefulInteractiveElement as _, Styled as _, Window, div, img, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    ActiveTheme as _, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    menu::{ContextMenuExt as _, PopupMenuItem},
};
use kit::{column, error, row, run};
use locale::{t, tr_dynamic};
use phoenix_task::draft::SharedDraft;
use std::{
    collections::VecDeque,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use style::icon;

static FIRST_RUN_VERGE_IMPORT_CHECKED: AtomicBool = AtomicBool::new(false);

#[derive(Clone)]
pub(crate) struct Snapshot {
    verge: SharedDraft<IVerge>,
    profiles: SharedDraft<IProfiles>,
    mode: String,
    state: RunStateView,
    failure: Option<String>,
    ready: bool,
}

impl Snapshot {
    pub(crate) async fn read() -> Self {
        let clash = Config::clash().await.data_arc();
        // Only recorded while the core is stopped, which matters more than an older proxy failure.
        let failure = CoreManager::global()
            .get_startup_error()
            .map(|failure| failure.detail().to_owned())
            .or_else(|| {
                notification::pending_failures()
                    .last()
                    .map(|failure| failure.detail.to_string())
            })
            .or_else(|| notification::sidecar_failure().map(|detail| detail.to_string()));
        Self {
            verge: Config::verge().await.data_arc(),
            profiles: Config::profiles().await.data_arc(),
            mode: clash.get_mode().unwrap_or_else(|| "rule".into()),
            state: RUN_STATE.state().to_view(),
            failure,
            ready: resolve::is_resolve_done() || desktop::is_preview(),
        }
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn window_icon(&self) -> Option<std::sync::Arc<image::RgbaImage>> {
        brand::raster(&self.verge, 128).ok().map(std::sync::Arc::new)
    }

    fn running(&self) -> bool {
        self.state.mode != RunningMode::NotRunning
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Page {
    Home,
    Proxies,
    Profiles,
    Connections,
    Rules,
    Logs,
    Unlock,
    Settings,
}

impl Page {
    const ALL: [Self; 8] = [
        Self::Home,
        Self::Proxies,
        Self::Profiles,
        Self::Connections,
        Self::Rules,
        Self::Logs,
        Self::Unlock,
        Self::Settings,
    ];

    const fn details(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::Home => ("home", "Home", "HomeOutlined"),
            Self::Proxies => ("proxies", "Proxies", "WifiOutlined"),
            Self::Profiles => ("profiles", "Profiles", "DnsOutlined"),
            Self::Connections => ("connections", "Connections", "LanguageOutlined"),
            Self::Rules => ("rules", "Rules", "ForkRightOutlined"),
            Self::Logs => ("logs", "Logs", "SubjectOutlined"),
            Self::Unlock => ("unlock", "Test", "LockOpenOutlined"),
            Self::Settings => ("settings", "Settings", "SettingsOutlined"),
        }
    }

    fn title(self) -> String {
        let (key, _, _) = self.details();
        tr_dynamic(&format!("layout.components.navigation.tabs.{key}")).to_string()
    }

    fn path(self) -> String {
        match self {
            Self::Home => "/".to_owned(),
            Self::Profiles => "/profile".to_owned(),
            _ => format!("/{}", self.details().0),
        }
    }

    fn from_key(key: &str) -> Option<Self> {
        match key.trim_start_matches('/') {
            "" => Some(Self::Home),
            "profile" => Some(Self::Profiles),
            key => Self::ALL.into_iter().find(|p| p.details().0 == key),
        }
    }

    fn order(config: &IVerge) -> Vec<Self> {
        let mut pages = Vec::with_capacity(Self::ALL.len());
        for page in config
            .menu_order
            .iter()
            .flatten()
            .filter_map(|value| Self::from_key(value))
            .chain(Self::ALL)
        {
            if !pages.contains(&page) {
                pages.push(page);
            }
        }
        pages
    }
}

pub(crate) fn new_version_label(version: &str) -> String {
    format::template(&t!("settings.modals.update.title"), &[("{{version}}", version)])
}

#[derive(PartialEq, Eq)]
struct Toast {
    text: String,
    error: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct CoreRun {
    mode: RunningMode,
    generation: Option<u64>,
}

impl CoreRun {
    const fn new(state: &RunStateView, generation: Option<u64>) -> Self {
        Self {
            mode: state.mode,
            generation: if matches!(state.mode, RunningMode::NotRunning) {
                None
            } else {
                generation
            },
        }
    }

    fn changed(&mut self, state: &RunStateView, generation: Option<u64>) -> bool {
        let next = Self::new(state, generation);
        std::mem::replace(self, next) != next
    }
}

pub(crate) struct Workspace {
    core_run: CoreRun,
    proxy_source: ProxySource,
    snapshot: Snapshot,
    page: Page,
    history: pointer::History<Page>,
    autoscroll: pointer::Autoscroll,
    reorder: bool,
    home: Option<Entity<home::Home>>,
    proxies: Option<Entity<proxies::ProxiesPage>>,
    profiles: Option<Entity<profiles::ProfilesPage>>,
    connections: Option<Entity<connections::Connections>>,
    rules: Option<Entity<rules::Rules>>,
    rule_source: rules::RuleSource,
    logs: Option<Entity<logs::Logs>>,
    unlock: Option<Entity<unlock::Unlock>>,
    settings: Option<Entity<settings::Settings>>,
    meter: Entity<streams::Meter>,
    sidebar: Entity<Sidebar>,
    active_view: Option<gpui::AnyView>,
    notices: VecDeque<Toast>,
    toast_timeout: Option<gpui::Task<()>>,
    generation: u64,
    paused: bool,
    focused: bool,
    problem: Entity<problem::Problem>,
    collapsed: bool,
    #[cfg(not(target_os = "macos"))]
    quitting: bool,
}

impl Workspace {
    pub(crate) fn new(snapshot: Snapshot, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let page = snapshot
            .verge
            .start_page
            .as_deref()
            .and_then(Page::from_key)
            .unwrap_or(Page::Home);
        style::apply(&snapshot.verge, window.appearance(), cx);
        desktop::match_titlebar(window, cx);
        cx.observe_window_appearance(window, |view, window, cx| {
            brand::system_appearance(window.appearance());
            style::apply(&view.snapshot.verge, window.appearance(), cx);
            view.invalidate_layout(cx);
            desktop::match_titlebar(window, cx);
        })
        .detach();
        cx.observe_keystrokes(|view, event, window, cx| {
            if view.autoscroll.stop() {
                cx.notify();
            }
            let key = &event.keystroke;
            if key.modifiers.secondary(cx) && !key.modifiers.alt && !key.modifiers.shift {
                if window.has_active_dialog(cx) {
                    return;
                }
                match key.key.as_str() {
                    "k" => view.open_finder(window, cx),
                    "f" => view.focus_search(window, cx),
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" => {
                        let offset = usize::from(key.key.as_bytes()[0] - b'1');
                        view.navigate(Page::order(&view.snapshot.verge)[offset], window, cx);
                    }
                    "," => view.navigate(Page::Settings, window, cx),
                    "b" => view.collapse(cx),
                    "r" => {
                        view.invalidate_rules(cx);
                        view.refresh(cx);
                    }
                    "w" => WindowManager::hide_main_window(),
                    #[cfg(not(target_os = "macos"))]
                    "q" => view.quit(cx),
                    _ => {}
                }
            } else if key.key == "escape" && !view.notices.is_empty() && !window.has_active_dialog(cx) {
                view.dismiss_notice(cx);
            }
        })
        .detach();
        let collapsed = snapshot.verge.collapse_navbar.unwrap_or(false);
        let meter = cx.new(|_| streams::Meter::default());
        let owner = cx.weak_entity();
        let sidebar = cx.new(|_| Sidebar(owner));
        let mut workspace = Self {
            core_run: CoreRun::new(
                &snapshot.state,
                CoreManager::global().current_core_readiness_generation(),
            ),
            proxy_source: ProxySource::default(),
            snapshot,
            page,
            history: pointer::History::new(page),
            autoscroll: pointer::Autoscroll::default(),
            collapsed,
            meter,
            sidebar,
            reorder: false,
            home: None,
            proxies: None,
            profiles: None,
            connections: None,
            rules: None,
            rule_source: rules::RuleSource::default(),
            logs: None,
            unlock: None,
            settings: None,
            active_view: None,
            notices: VecDeque::new(),
            toast_timeout: None,
            generation: 0,
            paused: false,
            focused: true,
            problem: problem::Problem::new(cx),
            #[cfg(not(target_os = "macos"))]
            quitting: false,
        };
        workspace.update_meter(cx);
        workspace.navigate(page, window, cx);
        if !FIRST_RUN_VERGE_IMPORT_CHECKED.swap(true, Ordering::AcqRel) {
            let task = tokio::spawn(feat::check_first_run_verge_import());
            cx.spawn_in(window, async move |_, cx| {
                let Ok(Ok(Some(summary))) = task.await else {
                    return;
                };
                let _ = cx.update(|window, cx| {
                    verge_import::open(summary, true, window, cx);
                });
            })
            .detach();
        }
        workspace
    }

    fn open_finder(&self, window: &mut Window, cx: &mut Context<Self>) {
        finder::Finder::open(Page::order(&self.snapshot.verge), window, cx);
    }

    fn click_logo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.snapshot.verge.logo_action.as_deref() {
            Some("theme") => {
                // The picker opens over the current page.
                let settings = self
                    .settings
                    .get_or_insert_with(|| cx.new(|cx| settings::Settings::new(self.proxy_source.clone(), window, cx)));
                settings.update(cx, |page, cx| page.open_themes(window, cx));
            }
            Some("home") => self.navigate(Page::Home, window, cx),
            Some("settings") => self.navigate(Page::Settings, window, cx),
            _ => self.open_finder(window, cx),
        }
    }

    fn focus_search(&self, window: &mut Window, cx: &mut Context<Self>) {
        match self.page {
            Page::Proxies => {
                if let Some(page) = &self.proxies {
                    page.update(cx, |view, cx| view.focus_search(window, cx));
                }
            }
            Page::Profiles => {
                if let Some(page) = &self.profiles {
                    page.update(cx, |view, cx| view.focus_search(window, cx));
                }
            }
            Page::Connections => {
                if let Some(page) = &self.connections {
                    page.update(cx, |view, cx| view.focus_search(window, cx));
                }
            }
            Page::Rules => {
                if let Some(page) = &self.rules {
                    page.update(cx, |view, cx| view.focus_search(window, cx));
                }
            }
            Page::Logs => {
                if let Some(page) = &self.logs {
                    page.update(cx, |view, cx| view.focus_search(window, cx));
                }
            }
            Page::Settings => {
                if let Some(page) = &self.settings {
                    page.update(cx, |view, cx| view.focus_search(window, cx));
                }
            }
            Page::Home | Page::Unlock => self.open_finder(window, cx),
        }
    }

    pub(crate) fn navigate(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        if page == self.page && self.active_view.is_some() {
            return;
        }
        self.stop_page(cx);
        self.page = page;
        gpui::App::notify(cx, self.sidebar.entity_id());
        self.history.visit(page);
        let view: gpui::AnyView = match page {
            Page::Home => {
                let snapshot = self.snapshot.clone();
                let meter = self.meter.clone();
                self.home
                    .get_or_insert_with(|| cx.new(|cx| home::Home::new(snapshot, meter, self.proxy_source.clone(), cx)))
                    .clone()
                    .into()
            }
            Page::Proxies => self
                .proxies
                .get_or_insert_with(|| cx.new(|cx| proxies::ProxiesPage::new(self.proxy_source.clone(), window, cx)))
                .clone()
                .into(),
            Page::Profiles => self
                .profiles
                .get_or_insert_with(|| cx.new(|cx| profiles::ProfilesPage::new(window, cx)))
                .clone()
                .into(),
            Page::Connections => self
                .connections
                .get_or_insert_with(|| {
                    cx.new(|cx| connections::Connections::new(self.proxy_source.clone(), window, cx))
                })
                .clone()
                .into(),
            Page::Rules => self
                .rules
                .get_or_insert_with(|| cx.new(|cx| rules::Rules::new(window, cx)))
                .clone()
                .into(),
            Page::Logs => self
                .logs
                .get_or_insert_with(|| cx.new(|cx| logs::Logs::new(window, cx)))
                .clone()
                .into(),
            Page::Unlock => self
                .unlock
                .get_or_insert_with(|| cx.new(unlock::Unlock::new))
                .clone()
                .into(),
            Page::Settings => self
                .settings
                .get_or_insert_with(|| cx.new(|cx| settings::Settings::new(self.proxy_source.clone(), window, cx)))
                .clone()
                .into(),
        };
        self.active_view = Some(view);
        self.sync_problem(cx);
        self.refresh_page(cx);
        cx.notify();
    }

    fn travel(&mut self, direction: gpui::NavigationDirection, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(page) = self.history.step(direction) {
            self.navigate(page, window, cx);
        }
    }

    pub(crate) fn open_core_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.navigate(Page::Settings, window, cx);
        if let Some(settings) = &self.settings {
            settings.update(cx, |page, cx| page.open_core(window, cx));
        }
    }

    fn open_update(&mut self, version: String, window: &mut Window, cx: &mut Context<Self>) {
        self.navigate(Page::Settings, window, cx);
        if let Some(settings) = &self.settings {
            settings.update(cx, |page, cx| page.open_update(version, window, cx));
        }
    }

    /// Home edits the website test list in place, like the system proxy editor.
    pub(crate) fn open_test_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let settings = self
            .settings
            .get_or_insert_with(|| cx.new(|cx| settings::Settings::new(self.proxy_source.clone(), window, cx)));
        settings.update(cx, |page, cx| {
            page.open_test_list(window, cx);
        });
    }

    pub(crate) fn open_system_settings(&mut self, tun: bool, window: &mut Window, cx: &mut Context<Self>) {
        // Home opens the same editor in place, without changing the active page.
        let settings = self
            .settings
            .get_or_insert_with(|| cx.new(|cx| settings::Settings::new(self.proxy_source.clone(), window, cx)));
        settings.update(cx, |page, cx| {
            page.open_system(tun, window, cx);
        });
    }

    fn stop_page(&self, cx: &mut Context<Self>) {
        match self.page {
            Page::Proxies => {
                if let Some(page) = &self.proxies {
                    page.update(cx, |page, cx| page.deactivate(cx));
                }
            }
            Page::Connections => {
                if let Some(page) = &self.connections {
                    page.update(cx, |page, _| page.stop());
                }
            }
            Page::Rules => {
                if let Some(page) = &self.rules {
                    page.update(cx, |page, _| page.stop_test());
                }
            }
            Page::Logs => {
                if let Some(page) = &self.logs {
                    page.update(cx, |page, _| page.stop());
                }
            }
            Page::Home => {
                if let Some(page) = &self.home {
                    page.update(cx, |page, cx| page.stop(cx));
                }
            }
            _ => {}
        }
    }

    fn refresh_page(&self, cx: &mut Context<Self>) {
        if self.paused {
            return;
        }
        match self.page {
            Page::Home => {
                if let Some(page) = &self.home {
                    page.update(cx, |page, cx| {
                        page.activate(self.snapshot.clone(), self.rule_source.clone(), cx);
                    });
                }
            }
            Page::Proxies => {
                if let Some(page) = &self.proxies {
                    page.update(cx, |page, cx| page.refresh(cx));
                }
            }
            Page::Profiles => {
                if let Some(page) = &self.profiles {
                    page.update(cx, |page, cx| page.refresh(cx));
                }
            }
            Page::Connections => {
                if let Some(page) = &self.connections {
                    page.update(cx, |page, cx| page.start(&self.snapshot, cx));
                }
            }
            Page::Rules => {
                if let Some(page) = &self.rules {
                    page.update(cx, |page, cx| page.refresh(self.rule_source.clone(), cx));
                }
            }
            Page::Logs => {
                if let Some(page) = &self.logs {
                    page.update(cx, |page, cx| page.start(self.snapshot.running(), cx));
                }
            }
            Page::Settings => {
                if let Some(page) = &self.settings {
                    page.update(cx, |page, cx| page.refresh(cx));
                }
            }
            Page::Unlock => {}
        }
    }

    fn refresh(&mut self, cx: &Context<Self>) {
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        run(cx, async { Ok(Snapshot::read().await) }, move |view, result, cx| {
            if generation != view.generation {
                return;
            }
            let Ok(snapshot) = result else {
                return;
            };
            let old = &view.snapshot.verge;
            let new = &snapshot.verge;
            if old.theme_mode != new.theme_mode
                || old.theme_setting != new.theme_setting
                || old.language != new.language
            {
                style::apply(new, cx.window_appearance(), cx);
                view.invalidate_layout(cx);
                desktop::refresh_titlebar();
            }
            if old.collapse_navbar != new.collapse_navbar {
                view.collapsed = new.collapse_navbar.unwrap_or(false);
            }
            if !std::sync::Arc::ptr_eq(old, new) {
                gpui::App::notify(cx, view.sidebar.entity_id());
            }
            view.snapshot = snapshot;
            view.update_meter(cx);
            view.sync_problem(cx);
            view.refresh_page(cx);
        });
    }

    fn invalidate_rules(&mut self, cx: &mut Context<Self>) {
        self.proxy_source.invalidate();
        self.rule_source = rules::RuleSource::default();
        if let Some(rules) = &self.rules {
            rules.update(cx, rules::Rules::invalidate);
        }
        if let Some(home) = &self.home {
            home.update(cx, |page, _| page.invalidate(self.rule_source.clone()));
        }
    }

    pub(crate) fn changed(&mut self, event: FrontendEvent, cx: &mut Context<Self>) {
        match event {
            // The strip below the page header shows this one, along with what to do about it.
            FrontendEvent::NoticeMessage {
                status: NoticeStatus::CoreStartError,
                ..
            } if self.page != Page::Settings => self.refresh(cx),
            FrontendEvent::NoticeMessage { status, message } => {
                if let Some((text, failure)) = describe_notice(status, &message) {
                    self.toast(text, failure, cx);
                }
            }
            FrontendEvent::RunStateChanged { state } => {
                if self
                    .core_run
                    .changed(&state, CoreManager::global().current_core_readiness_generation())
                {
                    self.invalidate_rules(cx);
                }
                self.snapshot.state = state;
                self.update_meter(cx);
                self.refresh(cx);
            }
            FrontendEvent::ProfileUpdateStarted { uid } | FrontendEvent::ProfileUpdateCompleted { uid } => {
                if !uid.is_empty() && matches!(self.page, Page::Profiles | Page::Home) {
                    self.refresh(cx);
                }
            }
            FrontendEvent::RefreshClash => {
                self.invalidate_rules(cx);
                self.refresh(cx);
            }
            FrontendEvent::ProfileChanged { current_profile_id } => {
                self.invalidate_rules(cx);
                logging!(debug, Type::Config, "Profile changed to {current_profile_id}");
                self.refresh(cx);
            }
            FrontendEvent::TimerUpdated { profile_index } => {
                if self.page == Page::Profiles && !profile_index.is_empty() {
                    self.refresh(cx);
                }
            }
            FrontendEvent::UpdateReadyChanged => gpui::App::notify(cx, self.sidebar.entity_id()),
            FrontendEvent::RefreshProxyConfig => {
                self.proxy_source.invalidate();
                if matches!(self.page, Page::Home | Page::Proxies | Page::Settings) {
                    self.refresh(cx);
                }
            }
            _ => self.refresh(cx),
        }
    }

    fn sync_problem(&self, cx: &mut Context<Self>) {
        self.problem.update(cx, |problem, cx| {
            problem.sync(&self.snapshot, self.page == Page::Settings, cx);
        });
    }

    fn update_meter(&self, cx: &mut Context<Self>) {
        let config = &self.snapshot.verge;
        let running = self.snapshot.running();
        let graph = config.traffic_graph.unwrap_or(true);
        let visible = !self.paused && (self.focused || !config.pause_render_traffic_stats_on_blur.unwrap_or(false));
        self.meter.update(cx, |meter, cx| {
            if meter.graph_enabled != graph {
                meter.graph_enabled = graph;
                cx.notify();
            }
            if !running {
                meter.clear(cx);
            }
            meter.set_active(running, visible, config.enable_memory_usage.unwrap_or(true), cx);
        });
    }

    pub(crate) fn pause(&mut self, cx: &mut Context<Self>) {
        self.paused = true;
        self.autoscroll.stop();
        self.toast_timeout = None;
        self.stop_page(cx);
        if let Some(page) = &self.logs {
            page.update(cx, |page, _| page.release_memory());
        }
        if let Some(page) = &self.settings {
            page.update(cx, |page, cx| page.suspend(cx));
        }
        self.update_meter(cx);
    }

    pub(crate) fn resume(&mut self, _window: &mut Window, cx: &Context<Self>) {
        let was_paused = self.paused;
        self.paused = false;
        self.focused = true;
        if was_paused {
            self.schedule_notice(cx);
            self.refresh(cx);
        }
    }

    pub(crate) fn focus_changed(&mut self, focused: bool, cx: &mut Context<Self>) {
        self.focused = focused;
        if !focused && self.autoscroll.stop() {
            cx.notify();
        }
        self.update_meter(cx);
    }

    pub(crate) fn toast(&mut self, text: String, error: bool, cx: &mut Context<Self>) {
        let next = Toast { text, error };
        if self.notices.back() == Some(&next) {
            return;
        }
        if self.notices.len() == 32 {
            self.notices.remove(1);
        }
        self.notices.push_back(next);
        if self.notices.len() == 1 {
            self.schedule_notice(cx);
        }
        cx.notify();
    }

    fn dismiss_notice(&mut self, cx: &mut Context<Self>) {
        self.notices.pop_front();
        self.schedule_notice(cx);
        cx.notify();
    }

    fn schedule_notice(&mut self, cx: &Context<Self>) {
        self.toast_timeout = None;
        if self.paused {
            return;
        }
        let Some(current) = self.notices.front() else { return };
        let seconds = if current.error { 10 } else { 4 };
        self.toast_timeout = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(seconds)).await;
            let _ = this.update(cx, Self::dismiss_notice);
        }));
    }

    fn invalidate_layout(&self, cx: &mut gpui::App) {
        cx.notify(self.sidebar.entity_id());
        cx.notify(self.meter.entity_id());
        if let Some(active) = &self.active_view {
            cx.notify(active.entity_id());
        }
        if let Some(home) = &self.home {
            cx.notify(home.entity_id());
        }
        if let Some(proxies) = &self.proxies {
            cx.notify(proxies.entity_id());
        }
    }

    fn collapse(&mut self, cx: &mut Context<Self>) {
        self.invalidate_layout(cx);
        self.collapsed = !self.collapsed;
        let collapsed = self.collapsed;
        run(
            cx,
            async move {
                feat::patch_verge_config(IVerge {
                    collapse_navbar: Some(collapsed),
                    ..Default::default()
                })
                .await?;
                Ok(())
            },
            move |this, result, cx| {
                if let Err(err) = result {
                    this.invalidate_layout(cx);
                    this.collapsed = this.snapshot.verge.collapse_navbar.unwrap_or(false);
                    error(err);
                }
            },
        );
        cx.notify();
    }

    /// On macOS the tray menu has Cmd+Q.
    #[cfg(not(target_os = "macos"))]
    fn quit(&mut self, cx: &mut Context<Self>) {
        if desktop::is_preview() {
            desktop::exit(false);
            return;
        }
        if self.quitting {
            return;
        }
        self.quitting = true;
        run(
            cx,
            async {
                feat::quit().await;
                Ok(())
            },
            |view, _, _| view.quitting = false,
        );
        cx.notify();
    }
}

impl Workspace {
    fn set_order(&self, order: Vec<Page>, cx: &Context<Self>) {
        let menu_order = order.into_iter().map(|page| page.path().into()).collect();
        run(
            cx,
            async move {
                feat::patch_verge_config(IVerge {
                    menu_order: Some(menu_order),
                    ..Default::default()
                })
                .await?;
                Ok(())
            },
            |view, result, cx| match result {
                Ok(()) => view.refresh(cx),
                Err(err) => error(err),
            },
        );
    }

    fn nav_item(
        &self,
        page: Page,
        index: usize,
        compact: bool,
        height: f32,
        cx: &Context<Self>,
    ) -> gpui::Stateful<Div> {
        let selected = self.page == page;
        let title = page.title();
        let theme = cx.theme();
        let accent = theme.primary;
        let text = if selected { accent } else { theme.foreground };
        let mode = self.snapshot.verge.menu_icon.as_deref().unwrap_or("monochrome");
        let no_icon = !compact && mode == "disable";
        let colorful = mode == "colorful";
        let entry = row()
            .id(("nav", index))
            .tab_index(index as isize)
            .relative()
            .w_full()
            .h(px(height))
            .flex_shrink_0()
            .rounded(px(11.))
            .cursor_pointer()
            .text_color(text)
            .when_else(compact || no_icon, |d| d.justify_center(), |d| d.pl(px(14.)))
            .gap(px(13.))
            .child(motion::wash(text.alpha(0.09), 11.).enabled(!selected))
            .when(!no_icon && !colorful, |d| {
                d.child(kit::material(page.details().2, 22., text))
            })
            .when(colorful, |d| {
                d.child(img(format!("interface/itemicon/{}.svg", page.details().0)).size(px(28.)))
                    .when(!compact, |d| d.gap_1())
            })
            .when(!compact, |d| {
                d.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(15.))
                        .line_height(px(22.))
                        .font_weight(if selected { FontWeight::BOLD } else { FontWeight::MEDIUM })
                        .child(title.clone()),
                )
            })
            .on_click(cx.listener(move |view, _, window, cx| view.navigate(page, window, cx)))
            .when(self.reorder, |d| {
                d.on_drag(page, |page, _, _, cx| cx.new(|_| NavDrag(*page)))
                    .drag_over::<Page>(move |style, _, _, _| style.bg(accent.opacity(0.25)))
                    .on_drop(cx.listener(move |view, dragged: &Page, _, cx| {
                        let mut order = Page::order(&view.snapshot.verge);
                        if let Some(old) = order.iter().position(|p| p == dragged)
                            && old != index
                        {
                            order.remove(old);
                            order.insert(index, *dragged);
                            view.set_order(order, cx);
                        }
                    }))
            });
        entry.when(compact, |d| {
            d.tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(title.clone()).build(window, cx))
        })
    }

    fn update_item(version: String, compact: bool, cx: &Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let label = format!("{} v{version}", t!("settings.modals.update.actions.update"));
        let hint = new_version_label(&version);
        row()
            .id("update-ready")
            .mx(px(12.))
            .mb(px(9.))
            .px(px(9.))
            .h(px(37.))
            .gap(px(7.))
            .rounded(px(9.))
            .bg(theme.primary.opacity(0.14))
            .hover(|s| s.bg(theme.primary.opacity(0.22)))
            .cursor_pointer()
            .flex_shrink_0()
            .when(compact, |d| d.justify_center())
            .child(kit::material("DownloadRounded", 17., theme.primary))
            .when(!compact, |d| {
                d.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(13.))
                        .text_color(theme.primary)
                        .truncate()
                        .child(label),
                )
            })
            .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(hint.clone()).build(window, cx))
            .on_click(cx.listener(move |view, _, window, cx| view.open_update(version.clone(), window, cx)))
    }

    fn compact(&self, window: &Window) -> bool {
        let size = window.viewport_size();
        self.collapsed || size.width < px(760.) || size.height < px(570.)
    }

    fn meter_height(&self) -> f32 {
        54. + if self.snapshot.verge.traffic_graph.unwrap_or(true) {
            66.
        } else {
            0.
        } + if self.snapshot.verge.enable_memory_usage.unwrap_or(true) {
            30.
        } else {
            0.
        }
    }
}

struct Sidebar(gpui::WeakEntity<Workspace>);

impl Render for Sidebar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.0
            .update(cx, |workspace, cx| {
                Self::navigation(
                    workspace,
                    workspace.compact(window),
                    window.viewport_size().height.into(),
                    cx,
                )
            })
            .unwrap_or_else(|_| div())
    }
}

impl Sidebar {
    fn navigation(workspace: &Workspace, compact: bool, available_height: f32, cx: &Context<Workspace>) -> Div {
        let theme = cx.theme();
        let unlocked = workspace.reorder;
        let menu = Page::order(&workspace.snapshot.verge);
        let original = menu == Page::ALL;
        let owned = cx.weak_entity();
        let heading = t!("layout.components.navigation.findPlaceholder");
        let logo_action = workspace.snapshot.verge.logo_action.as_deref().unwrap_or_default();
        let hint = match logo_action {
            "theme" => t!("settings.components.verge.basic.fields.themeMode").to_string(),
            "home" => Page::Home.title(),
            "settings" => Page::Settings.title(),
            _ => format!("{heading} · {} K", finder::MODIFIER),
        };
        let update = SilentUpdater::global().ready_version();
        let show_finder = !compact && available_height >= 645.;
        let brand = row()
            .id("brand")
            .h(px(68.))
            .gap(px(8.))
            .flex_shrink_0()
            .when_else(logo_action == "none", caption::drag, |logo| {
                logo.cursor_pointer()
                    .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(hint.clone()).build(window, cx))
                    .on_click(cx.listener(|view, _, window, cx| view.click_logo(window, cx)))
            })
            .when_else(compact, |d| d.justify_center(), |d| d.pl(px(17.)))
            .child(img(brand::image(cx)).size(px(40.)).flex_shrink_0())
            .when(!compact, |d| {
                d.child(
                    row()
                        .gap_0()
                        .text_size(px(16.))
                        .font_weight(FontWeight::BOLD)
                        .child("Clash ")
                        .child(div().text_color(theme.primary).child("Phoenix")),
                )
            });
        let spacing = if compact { 8. } else { 6. };
        let meter_height = if compact { 0. } else { workspace.meter_height() };
        let item_height = ((available_height
            - 92.
            - (if show_finder { 46. } else { 0. })
            - (if update.is_some() { 46. } else { 0. })
            - meter_height
            - spacing * 7.)
            / 8.)
            .clamp(36., if compact { 52. } else { 48. });
        let slots = motion::Slots::default();
        let current = menu.iter().position(|page| *page == workspace.page).unwrap_or_default();
        let selection = theme.primary.alpha(if theme.is_dark() { 0.18 } else { 0.11 });
        // Measure the rows and their highlight inside the same scrolled coordinate space.
        let entries = column()
            .flex_shrink_0()
            .on_children_prepainted({
                let slots = std::rc::Rc::clone(&slots);
                move |bounds, _, _| *slots.borrow_mut() = bounds
            })
            .gap(px(spacing))
            .py(px(8.))
            .px(px(10.))
            .child(motion::slide("page", &slots, current, selection, 11.))
            .children(
                menu.into_iter()
                    .enumerate()
                    .map(|(n, page)| workspace.nav_item(page, n, compact, item_height, cx)),
            );
        let nav = column()
            .id("navigation")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(entries)
            .context_menu(move |menu, _, _| {
                let collapse = owned.clone();
                let reorder = owned.clone();
                let restore = owned.clone();
                menu.item(
                    PopupMenuItem::new(if compact {
                        t!("layout.components.navigation.menu.expandNavBar")
                    } else {
                        t!("layout.components.navigation.menu.collapseNavBar")
                    })
                    .on_click(move |_, _, cx| {
                        let _ = collapse.update(cx, |view, cx| view.collapse(cx));
                    }),
                )
                .item(
                    PopupMenuItem::new(if unlocked {
                        t!("layout.components.navigation.menu.lock")
                    } else {
                        t!("layout.components.navigation.menu.unlock")
                    })
                    .on_click(move |_, _, cx| {
                        let _ = reorder.update(cx, |view, cx| {
                            view.reorder = !view.reorder;
                            gpui::App::notify(cx, view.sidebar.entity_id());
                        });
                    }),
                )
                .item(
                    PopupMenuItem::new(t!("layout.components.navigation.menu.restoreDefaultOrder"))
                        .disabled(original)
                        .on_click(move |_, _, cx| {
                            let _ = restore.update(cx, |view, cx| view.set_order(Page::ALL.to_vec(), cx));
                        }),
                )
            });
        column()
            .size_full()
            .gap_0()
            .child(brand)
            .when(workspace.reorder && !compact, |side| {
                side.child(
                    div()
                        .mx_auto()
                        .p_1()
                        .text_size(px(style::TEXT_SM))
                        .bg(theme.warning)
                        .text_color(theme.warning_foreground)
                        .rounded_md()
                        .child(t!("layout.components.navigation.menu.reorderMode")),
                )
            })
            .child(nav)
            .when_some(update, |side, version| {
                side.child(Workspace::update_item(version, compact, cx))
            })
            .when(show_finder, |side| {
                side.child(
                    row()
                        .id("jump-to")
                        .mx(px(12.))
                        .mb(px(9.))
                        .px(px(9.))
                        .h(px(37.))
                        .gap(px(7.))
                        .rounded(px(9.))
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.background)
                        .cursor_pointer()
                        .flex_shrink_0()
                        .text_color(theme.muted_foreground)
                        .hover(|s| s.border_color(theme.primary.opacity(0.6)))
                        .child(kit::material("SearchRounded", 17., theme.muted_foreground))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(style::TEXT_MD))
                                .truncate()
                                .child(t!("layout.components.navigation.find")),
                        )
                        .child(
                            div()
                                .bg(theme.muted)
                                .rounded(px(4.))
                                .px(px(5.))
                                .text_size(px(style::TEXT_XS))
                                .line_height(px(20.))
                                .child(format!("{} K", finder::MODIFIER)),
                        )
                        .on_click(cx.listener(|view, _, window, cx| view.open_finder(window, cx))),
                )
            })
    }
}

impl Workspace {
    fn toast_view(&self, toast: &Toast, cx: &Context<Self>) -> Div {
        let color = if toast.error {
            cx.theme().danger
        } else {
            cx.theme().success
        };
        let position = self.snapshot.verge.notice_position.as_deref().unwrap_or("top-right");
        // Up there it would cover the buttons of a problem.
        let top = position.starts_with("top") && !self.problem.read(cx).visible();
        row()
            .absolute()
            .occlude()
            .w(px(352.))
            .max_w_full()
            .rounded(px(12.))
            .px_3()
            .py_3()
            .shadow_lg()
            .when(top, |d| d.top(px(68.)))
            .when(!top, |d| d.bottom_5())
            .when(position.ends_with("left"), |d| d.left_5())
            .when(!position.ends_with("left"), |d| d.right_5())
            .bg(cx.theme().background)
            .border_1()
            .border_color(color.opacity(0.42))
            .child(icon(
                if toast.error { "circle-alert" } else { "circle-check" },
                18.,
                color,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .line_clamp(6)
                    .child(kit::name(toast.text.clone())),
            )
            .child(
                Button::new("dismiss")
                    .ghost()
                    .small()
                    .child(kit::material("CloseRounded", 15., cx.theme().muted_foreground))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.dismiss_notice(cx);
                    })),
            )
    }
}

struct NavDrag(Page);

impl Render for NavDrag {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .bg(cx.theme().background)
            .rounded(px(8.))
            .p_3()
            .font_weight(FontWeight::BOLD)
            .child(self.0.title())
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let compact = self.compact(window);
        let mut main = column()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .gap_0()
            .pt(px(5.))
            .pr(px(1.));
        if let Some(page) = &self.active_view {
            // Meter samples should not reconstruct an unrelated list, form or editor.
            main = main.child(div().flex_1().w_full().min_h_0().overflow_hidden().child(
                if matches!(self.page, Page::Home | Page::Proxies) {
                    page.clone().into_any_element()
                } else {
                    page.clone()
                        .cached(gpui::StyleRefinement::default().size_full())
                        .into_any_element()
                },
            ));
        }
        if let Some(toast) = self.notices.front() {
            main = main.child(self.toast_view(toast, cx));
        }
        #[cfg(windows)]
        let controls = caption::controls(window, cx);
        let root = div()
            .flex()
            .size_full()
            .overflow_hidden()
            .bg(style::paper(cx))
            .text_color(cx.theme().foreground)
            .font_family(cx.theme().font_family.clone())
            .text_size(px(16.))
            .line_height(px(24.))
            .child(
                column()
                    .h_full()
                    .w(px(if compact { 72. } else { 200. }))
                    .flex_shrink_0()
                    .gap_0()
                    .pb(px(8.))
                    .when(!compact, |side| {
                        side.border_r_1().border_color(cx.theme().foreground.alpha(0.06))
                    })
                    .bg(style::paper(cx))
                    .child(
                        self.sidebar
                            .clone()
                            .cached(gpui::StyleRefinement::default().w_full().flex_1().min_h_0()),
                    )
                    .when(!compact, |side| {
                        side.child(
                            self.meter.clone().cached(
                                gpui::StyleRefinement::default()
                                    .w_full()
                                    .flex_shrink_0()
                                    .h(px(self.meter_height())),
                            ),
                        )
                    }),
            )
            .child(main);
        #[cfg(windows)]
        let root = root.child(controls);
        root.child(self.autoscroll.listener(cx))
            .children(self.autoscroll.marker(cx))
    }
}

fn with_detail(text: String, detail: &str) -> String {
    if detail.is_empty() {
        text
    } else {
        format!("{text}: {detail}")
    }
}

/// Text for a backend notice, following the original frontend's notice table. Notices with
/// pending state are taken here, so a notice is shown at most once; `None` means nothing to show.
pub(crate) fn describe_notice(status: NoticeStatus, message: &str) -> Option<(String, bool)> {
    use NoticeStatus as S;
    let error = |text: gpui::SharedString| Some((with_detail(text.to_string(), message), true));
    let info = |text: gpui::SharedString| Some((with_detail(text.to_string(), message), false));
    let raw = |fallback: &str| {
        Some((
            if message.is_empty() {
                fallback.to_owned()
            } else {
                message.to_owned()
            },
            true,
        ))
    };
    match status {
        S::ImportSubUrlOk => {
            desktop::navigate(Page::Profiles);
            Some((
                t!("shared.feedback.notifications.importSubscriptionSuccess").to_string(),
                false,
            ))
        }
        S::ImportSubUrlError => {
            desktop::navigate(Page::Profiles);
            raw("Profile import failed")
        }
        S::SetConfigError => raw("Configuration could not be applied"),
        S::ReactivateProfilesError => raw("Could not apply profiles"),
        S::UpdateFailed => raw("Update failed"),
        S::CoreStartError => CoreManager::global().get_startup_error().map(|failure| match failure {
            crate::core::manager::CoreFailure::ServiceCoreStopped(detail) => (
                with_detail(
                    t!("settings.feedback.errors.clash.serviceCoreStopped").to_string(),
                    &detail,
                ),
                true,
            ),
            crate::core::manager::CoreFailure::StartFailed(detail) => (
                with_detail(t!("settings.feedback.errors.clash.startFailed").to_string(), &detail),
                true,
            ),
        }),
        S::ServiceCoreRepairRequired => {
            // The original asks to repair the service; the service settings hold that action.
            if service::take_service_repair_notice() {
                desktop::open_core_settings();
            }
            None
        }
        S::ServiceCoreAppDataNotOwned => service::take_service_owner_notice().map(|command| {
            (
                format!(
                    "{} {command}",
                    t!("settings.feedback.notifications.clashService.appDataNotOwned")
                ),
                true,
            )
        }),
        S::ServiceCoreSidecarFallback => {
            use service::ServiceFallbackNotice as N;
            match service::take_service_fallback_notice()? {
                N::CoreRejected(reason) => Some((
                    format::template(
                        &t!("settings.feedback.notifications.clashService.permissionFallback"),
                        &[("{{reason}}", &reason)],
                    ),
                    true,
                )),
                N::NotAutoStarted => {
                    desktop::open_core_settings();
                    None
                }
                N::Unavailable => Some((
                    t!("settings.feedback.notifications.clashService.sidecarFallback").to_string(),
                    true,
                )),
            }
        }
        S::DnsOverrideAutoDisabled => crate::config::dns::take_dns_override_notice()
            .then(|| (t!("settings.modals.dns.protection.autoDisabled").to_string(), false)),
        S::EnhanceDiscardedKeys => crate::enhance::take_discarded_keys_notice().map(|keys| {
            (
                format::template(
                    &t!("profiles.page.feedback.notices.discardedKeys"),
                    &[("{{keys}}", &keys)],
                ),
                true,
            )
        }),
        S::EnhanceRetiredKeys => crate::enhance::take_retired_keys_notice().map(|keys| {
            (
                format::template(
                    &t!("profiles.page.feedback.notices.retiredKeys"),
                    &[("{{keys}}", &keys)],
                ),
                true,
            )
        }),
        S::TunModeAutoDisabled => info(t!("settings.sections.system.notifications.tunMode.autoDisabled")),
        S::TunModeAutoDisableFailed => error(t!("settings.sections.system.notifications.tunMode.autoDisableFailed")),
        S::AppRestartCoreStopFailed => error(t!("layout.feedback.errors.restartCoreStopFailed")),
        S::AppQuitCoreStopFailed => error(t!("layout.feedback.errors.quitCoreStopFailed")),
        S::UpdateWithClashProxy => info(t!("settings.feedback.notifications.updater.withClashProxySuccess")),
        S::UpdateFailedEvenWithClash => error(t!("settings.feedback.notifications.updater.withClashProxyFailed")),
        S::ConfigCoreChangeSuccess => info(t!("settings.feedback.notifications.clash.changeSuccess")),
        S::ConfigCoreChangeError => error(t!("settings.feedback.notifications.clash.changeFailed")),
        S::MixedPortFallback => {
            let (old, new) = message.split_once(',').unwrap_or((message, ""));
            Some((
                format::template(
                    &t!("settings.modals.clashPort.messages.automaticFallback"),
                    &[("{{oldPort}}", old), ("{{newPort}}", new)],
                ),
                false,
            ))
        }
        S::MixedPortFallbackError => Some((
            format::template(
                &t!("settings.modals.clashPort.messages.automaticFallbackFailed"),
                &[("{{error}}", message)],
            ),
            true,
        )),
        S::ConfigValidateBootError => error(t!("shared.feedback.validation.config.bootFailed")),
        S::ConfigValidateError => error(t!("shared.feedback.validation.config.failed")),
        S::ConfigValidateProcessTerminated => Some((
            t!("shared.feedback.validation.config.processTerminated").to_string(),
            true,
        )),
        S::ConfigValidateScriptError => error(t!("shared.feedback.validation.script.fileError")),
        S::ConfigValidateScriptSyntaxError => error(t!("shared.feedback.validation.script.syntaxError")),
        S::ConfigValidateScriptMissingMain => error(t!("shared.feedback.validation.script.missingMain")),
        S::ConfigValidateFileNotFound => error(t!("shared.feedback.validation.script.fileNotFound")),
        S::ConfigValidateYamlSyntaxError => error(t!("shared.feedback.validation.yaml.syntaxError")),
        S::ConfigValidateYamlReadError => error(t!("shared.feedback.validation.yaml.readError")),
        S::ConfigValidateYamlMappingError => error(t!("shared.feedback.validation.yaml.mappingError")),
        S::ConfigValidateMergeSyntaxError => error(t!("shared.feedback.validation.merge.syntaxError")),
        S::ConfigValidateMergeMappingError => error(t!("shared.feedback.validation.merge.mappingError")),
    }
}

/// Notices raised before the window could listen, read once it opens.
pub(crate) fn pending_notices() -> Vec<(String, bool)> {
    use NoticeStatus as S;
    let mut notices: Vec<_> = [
        S::DnsOverrideAutoDisabled,
        S::EnhanceDiscardedKeys,
        S::ServiceCoreSidecarFallback,
        S::ServiceCoreRepairRequired,
        S::ServiceCoreAppDataNotOwned,
    ]
    .into_iter()
    .filter_map(|status| describe_notice(status, ""))
    .collect();
    if crate::config::take_core_fallback_notice() {
        notices.push((
            t!("settings.feedback.notifications.clash.coreFallback").to_string(),
            false,
        ));
    }
    notices
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_new_core_run_invalidates_loaded_rules() {
        let mut state = RunStateView {
            mode: RunningMode::NotRunning,
            service_unavailable_reason: None,
            is_admin: false,
            op_in_flight: false,
            service_usable: true,
            tun_capable: true,
            service_needs_attention: false,
        };
        let mut run = CoreRun::new(&state, None);
        state.op_in_flight = true;
        assert!(!run.changed(&state, None));
        state.mode = RunningMode::Service;
        assert!(run.changed(&state, Some(1)));
        state.op_in_flight = false;
        assert!(!run.changed(&state, Some(1)));
        state.service_needs_attention = true;
        assert!(!run.changed(&state, Some(1)));
        assert!(run.changed(&state, Some(3)));
        state.mode = RunningMode::Sidecar;
        assert!(run.changed(&state, Some(3)));
        state.mode = RunningMode::NotRunning;
        assert!(run.changed(&state, None));
    }

    #[test]
    fn restored_routes_and_partial_menu_order_keep_every_page_reachable() {
        let config = IVerge {
            menu_order: Some(vec![
                "/profile".into(),
                "profiles".into(),
                "obsolete".into(),
                "logs".into(),
            ]),
            ..Default::default()
        };
        let order = Page::order(&config);
        assert_eq!(order.len(), 8);
        assert_eq!(order[..2], [Page::Profiles, Page::Logs]);
        assert!(Page::ALL.iter().all(|page| order.contains(page)));
    }
}
