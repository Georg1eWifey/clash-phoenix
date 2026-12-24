mod backups;
pub(crate) mod brand;
mod caption;
mod connections;
mod core_settings;
mod finder;
mod home;
pub(crate) mod kit;
mod locale;
mod logs;
mod motion;
mod network_settings;
mod pointer;
mod preferences;
mod problem;
mod profiles;
mod proxies;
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
    cmd,
    config::{Config, IProfiles, IVerge},
    core::{
        SilentUpdater,
        manager::RunningMode,
        notification::FrontendEvent,
        notify::NoticeStatus,
        runstate::{RUN_STATE, RunStateView},
    },
    desktop,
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
use kit::{column, error, row, run, tr};
use phoenix_draft::SharedDraft;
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
        let failure = cmd::get_core_startup_error()
            .map(|failure| failure.detail().to_owned())
            .or_else(|| {
                cmd::get_pending_failures()
                    .last()
                    .map(|failure| failure.detail.to_string())
            })
            .or_else(|| cmd::get_sidecar_failure().detail.map(|detail| detail.to_string()));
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
        let (key, fallback, _) = self.details();
        tr(&format!("layout.components.navigation.tabs.{key}"), fallback)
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
    tr("settings.modals.update.title", "New Version v{{version}}").replace("{{version}}", version)
}

#[derive(PartialEq, Eq)]
struct Toast {
    text: String,
    error: bool,
}

pub(crate) struct Workspace {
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
        let mut workspace = Self {
            snapshot,
            page,
            history: pointer::History::new(page),
            autoscroll: pointer::Autoscroll::default(),
            collapsed,
            meter,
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
            let task = tokio::spawn(async { cmd::check_clash_verge_import_prompt().await });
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
                    .get_or_insert_with(|| cx.new(|cx| settings::Settings::new(window, cx)));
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
        self.history.visit(page);
        let view: gpui::AnyView = match page {
            Page::Home => {
                let snapshot = self.snapshot.clone();
                let meter = self.meter.clone();
                self.home
                    .get_or_insert_with(|| cx.new(|cx| home::Home::new(snapshot, meter, cx)))
                    .clone()
                    .into()
            }
            Page::Proxies => self
                .proxies
                .get_or_insert_with(|| cx.new(|cx| proxies::ProxiesPage::new(window, cx)))
                .clone()
                .into(),
            Page::Profiles => self
                .profiles
                .get_or_insert_with(|| cx.new(|cx| profiles::ProfilesPage::new(window, cx)))
                .clone()
                .into(),
            Page::Connections => self
                .connections
                .get_or_insert_with(|| cx.new(|cx| connections::Connections::new(window, cx)))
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
                .get_or_insert_with(|| cx.new(|cx| settings::Settings::new(window, cx)))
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
            .get_or_insert_with(|| cx.new(|cx| settings::Settings::new(window, cx)));
        settings.update(cx, |page, cx| {
            page.open_test_list(window, cx);
        });
    }

    pub(crate) fn open_system_settings(&mut self, tun: bool, window: &mut Window, cx: &mut Context<Self>) {
        // Home opens the same editor in place, without changing the active page.
        let settings = self
            .settings
            .get_or_insert_with(|| cx.new(|cx| settings::Settings::new(window, cx)));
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
                desktop::refresh_titlebar();
            }
            if old.collapse_navbar != new.collapse_navbar {
                view.collapsed = new.collapse_navbar.unwrap_or(false);
            }
            view.snapshot = snapshot;
            view.update_meter(cx);
            view.sync_problem(cx);
            view.refresh_page(cx);
        });
    }

    fn invalidate_rules(&mut self, cx: &mut Context<Self>) {
        self.rule_source = rules::RuleSource::default();
        if let Some(rules) = &self.rules {
            rules.update(cx, rules::Rules::invalidate);
        }
        if let Some(home) = &self.home {
            home.update(cx, |page, _| page.invalidate(self.rule_source.clone()));
        }
    }

    pub(crate) fn changed(&mut self, event: FrontendEvent, cx: &mut Context<Self>) {
        if matches!(
            &event,
            FrontendEvent::RefreshClash | FrontendEvent::ProfileChanged { .. } | FrontendEvent::RunStateChanged { .. }
        ) {
            self.invalidate_rules(cx);
        }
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
                self.snapshot.state = state;
                self.update_meter(cx);
                self.refresh(cx);
            }
            FrontendEvent::ProfileUpdateStarted { uid } | FrontendEvent::ProfileUpdateCompleted { uid } => {
                if !uid.is_empty() && matches!(self.page, Page::Profiles | Page::Home) {
                    self.refresh(cx);
                }
            }
            FrontendEvent::ProfileChanged { current_profile_id } => {
                logging!(debug, Type::Config, "Profile changed to {current_profile_id}");
                self.refresh(cx);
            }
            FrontendEvent::TimerUpdated { profile_index } => {
                if self.page == Page::Profiles && !profile_index.is_empty() {
                    self.refresh(cx);
                }
            }
            FrontendEvent::UpdateReadyChanged => cx.notify(),
            FrontendEvent::RefreshProxyConfig if self.page != Page::Home && self.page != Page::Proxies => {}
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
        let visible = !self.paused && (self.focused || !config.pause_render_traffic_stats_on_blur.unwrap_or(true));
        self.meter.update(cx, |meter, cx| {
            meter.graph_enabled = config.traffic_graph.unwrap_or(true);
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

    fn collapse(&mut self, cx: &mut Context<Self>) {
        self.collapsed = !self.collapsed;
        let collapsed = self.collapsed;
        run(
            cx,
            async move {
                cmd::patch_verge_config(IVerge {
                    collapse_navbar: Some(collapsed),
                    ..Default::default()
                })
                .await?;
                Ok(())
            },
            move |this, result, _| {
                if let Err(err) = result {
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
                cmd::exit_app().await;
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
                cmd::patch_verge_config(IVerge {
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
        let label = format!("{} v{version}", tr("settings.modals.update.actions.update", "Update"));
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

    fn sidebar(&self, compact: bool, available_height: f32, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let color = theme.foreground;
        let unlocked = self.reorder;
        let menu = Page::order(&self.snapshot.verge);
        let original = menu == Page::ALL;
        let owned = cx.weak_entity();
        let heading = tr("layout.components.navigation.findPlaceholder", "Find a page or setting");
        let logo_action = self.snapshot.verge.logo_action.as_deref().unwrap_or_default();
        let hint = match logo_action {
            "theme" => tr("settings.components.verge.basic.fields.themeMode", "Color Scheme"),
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
        let meter_height = if compact {
            0.
        } else {
            54. + if self.snapshot.verge.traffic_graph.unwrap_or(true) {
                66.
            } else {
                0.
            } + if self.snapshot.verge.enable_memory_usage.unwrap_or(true) {
                30.
            } else {
                0.
            }
        };
        let item_height = ((available_height
            - 92.
            - (if show_finder { 46. } else { 0. })
            - (if update.is_some() { 46. } else { 0. })
            - meter_height
            - spacing * 7.)
            / 8.)
            .clamp(36., if compact { 52. } else { 48. });
        let slots = motion::Slots::default();
        let current = menu.iter().position(|page| *page == self.page).unwrap_or_default();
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
                    .map(|(n, page)| self.nav_item(page, n, compact, item_height, cx)),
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
                        tr(
                            "layout.components.navigation.menu.expandNavBar",
                            "Expand navigation bar",
                        )
                    } else {
                        tr(
                            "layout.components.navigation.menu.collapseNavBar",
                            "Collapse navigation bar",
                        )
                    })
                    .on_click(move |_, _, cx| {
                        let _ = collapse.update(cx, |view, cx| view.collapse(cx));
                    }),
                )
                .item(
                    PopupMenuItem::new(if unlocked {
                        tr("layout.components.navigation.menu.lock", "Lock menu order")
                    } else {
                        tr("layout.components.navigation.menu.unlock", "Unlock menu order")
                    })
                    .on_click(move |_, _, cx| {
                        let _ = reorder.update(cx, |view, cx| {
                            view.reorder = !view.reorder;
                            cx.notify();
                        });
                    }),
                )
                .item(
                    PopupMenuItem::new(tr(
                        "layout.components.navigation.menu.restoreDefaultOrder",
                        "Restore default order",
                    ))
                    .disabled(original)
                    .on_click(move |_, _, cx| {
                        let _ = restore.update(cx, |view, cx| view.set_order(Page::ALL.to_vec(), cx));
                    }),
                )
            });
        column()
            .h_full()
            .w(px(if compact { 72. } else { 200. }))
            .flex_shrink_0()
            .gap_0()
            .pb(px(8.))
            .when(!compact, |side| side.border_r_1().border_color(color.alpha(0.06)))
            .bg(style::paper(cx))
            .child(brand)
            .when(self.reorder && !compact, |side| {
                side.child(
                    div()
                        .mx_auto()
                        .p_1()
                        .text_size(px(12.))
                        .bg(theme.warning)
                        .text_color(theme.warning_foreground)
                        .rounded_md()
                        .child(tr("layout.components.navigation.menu.reorderMode", "Menu reorder mode")),
                )
            })
            .child(nav)
            .when_some(update, |side, version| {
                side.child(Self::update_item(version, compact, cx))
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
                                .text_size(px(13.))
                                .truncate()
                                .child(tr("layout.components.navigation.find", "Search")),
                        )
                        .child(
                            div()
                                .bg(theme.muted)
                                .rounded(px(4.))
                                .px(px(5.))
                                .text_size(px(11.))
                                .line_height(px(20.))
                                .child(format!("{} K", finder::MODIFIER)),
                        )
                        .on_click(cx.listener(|view, _, window, cx| view.open_finder(window, cx))),
                )
            })
            .when(!compact, |side| side.child(self.meter.clone()))
    }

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
        let size = window.viewport_size();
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
            main = main.child(
                div()
                    .flex_1()
                    .w_full()
                    .min_h_0()
                    .overflow_hidden()
                    .child(page.clone().cached(gpui::StyleRefinement::default().size_full())),
            );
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
            .child(self.sidebar(
                self.collapsed || size.width < px(760.) || size.height < px(570.),
                size.height.into(),
                cx,
            ))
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

fn fill(key: &str, fallback: &str, params: &[(&str, &str)]) -> String {
    params.iter().fold(tr(key, fallback), |text, (name, value)| {
        text.replace(&format!("{{{{{name}}}}}"), value)
    })
}

/// Text for a backend notice, following the original frontend's notice table. Notices with
/// pending state are taken here, so a notice is shown at most once; `None` means nothing to show.
pub(crate) fn describe_notice(status: NoticeStatus, message: &str) -> Option<(String, bool)> {
    use NoticeStatus as S;
    let error = |key: &str, fallback: &str| Some((with_detail(tr(key, fallback), message), true));
    let info = |key: &str, fallback: &str| Some((with_detail(tr(key, fallback), message), false));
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
                tr(
                    "shared.feedback.notifications.importSubscriptionSuccess",
                    "Import subscription successful",
                ),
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
        S::CoreStartError => cmd::get_core_startup_error().map(|failure| match failure {
            crate::core::manager::CoreFailure::ServiceCoreStopped(detail) => (
                with_detail(
                    tr(
                        "settings.feedback.errors.clash.serviceCoreStopped",
                        "The service's core stopped unexpectedly",
                    ),
                    &detail,
                ),
                true,
            ),
            crate::core::manager::CoreFailure::StartFailed(detail) => (
                with_detail(
                    tr("settings.feedback.errors.clash.startFailed", "Failed to start the core"),
                    &detail,
                ),
                true,
            ),
        }),
        S::ServiceCoreRepairRequired => {
            // The original asks to repair the service; the service settings hold that action.
            if cmd::take_service_repair_notice() {
                desktop::open_core_settings();
            }
            None
        }
        S::ServiceCoreAppDataNotOwned => cmd::take_service_owner_notice().map(|command| {
            (
                format!(
                    "{} {command}",
                    tr(
                        "settings.feedback.notifications.clashService.appDataNotOwned",
                        "The app data folder is not owned by your account. Run:"
                    )
                ),
                true,
            )
        }),
        S::ServiceCoreSidecarFallback => {
            use crate::core::service::ServiceFallbackNotice as N;
            match cmd::take_service_fallback_notice()? {
                N::CoreRejected(reason) => Some((
                    fill(
                        "settings.feedback.notifications.clashService.permissionFallback",
                        "{{reason}} Switched to normal mode (Sidecar).",
                        &[("reason", &reason)],
                    ),
                    true,
                )),
                N::NotAutoStarted => {
                    desktop::open_core_settings();
                    None
                }
                N::Unavailable => Some((
                    tr(
                        "settings.feedback.notifications.clashService.sidecarFallback",
                        "The service could not start the core. Switched to Sidecar mode.",
                    ),
                    true,
                )),
            }
        }
        S::DnsOverrideAutoDisabled => cmd::take_dns_override_notice().then(|| {
            (
                tr(
                    "settings.modals.dns.protection.autoDisabled",
                    "DNS Overwrite was disabled to preserve the custom DNS settings in the current subscription.",
                ),
                false,
            )
        }),
        S::EnhanceDiscardedKeys => cmd::take_discarded_keys_notice().map(|keys| {
            (
                fill(
                    "profiles.page.feedback.notices.discardedKeys",
                    "Extensions wrote {{keys}}, which Settings manages, so those values were discarded",
                    &[("keys", &keys)],
                ),
                true,
            )
        }),
        S::EnhanceRetiredKeys => cmd::take_retired_keys_notice().map(|keys| {
            (
                fill(
                    "profiles.page.feedback.notices.retiredKeys",
                    "{{keys}} in your extensions no longer does anything. Use Edit Rules, Edit Proxies or Edit Proxy Groups on the profile instead.",
                    &[("keys", &keys)],
                ),
                true,
            )
        }),
        S::TunModeAutoDisabled => info(
            "settings.sections.system.notifications.tunMode.autoDisabled",
            "TUN Mode automatically disabled",
        ),
        S::TunModeAutoDisableFailed => error(
            "settings.sections.system.notifications.tunMode.autoDisableFailed",
            "Failed to disable TUN Mode automatically",
        ),
        S::AppRestartCoreStopFailed => error(
            "layout.feedback.errors.restartCoreStopFailed",
            "The core could not be stopped safely, so the restart was cancelled",
        ),
        S::AppQuitCoreStopFailed => error(
            "layout.feedback.errors.quitCoreStopFailed",
            "The core could not be stopped safely, so quitting was cancelled",
        ),
        S::UpdateWithClashProxy => info(
            "settings.feedback.notifications.updater.withClashProxySuccess",
            "Update with Clash proxy successfully",
        ),
        S::UpdateFailedEvenWithClash => error(
            "settings.feedback.notifications.updater.withClashProxyFailed",
            "Update failed even with Clash proxy",
        ),
        S::ConfigCoreChangeSuccess => info(
            "settings.feedback.notifications.clash.changeSuccess",
            "Core changed successfully",
        ),
        S::ConfigCoreChangeError => error(
            "settings.feedback.notifications.clash.changeFailed",
            "Failed to change core",
        ),
        S::MixedPortFallback => {
            let (old, new) = message.split_once(',').unwrap_or((message, ""));
            Some((
                fill(
                    "settings.modals.clashPort.messages.automaticFallback",
                    "Port {{oldPort}} was in use, so this session runs on {{newPort}}.",
                    &[("oldPort", old), ("newPort", new)],
                ),
                false,
            ))
        }
        S::MixedPortFallbackError => Some((
            fill(
                "settings.modals.clashPort.messages.automaticFallbackFailed",
                "Automatic mixed proxy port fallback failed: {{error}}",
                &[("error", message)],
            ),
            true,
        )),
        S::ConfigValidateBootError => error(
            "shared.feedback.validation.config.bootFailed",
            "Boot subscription configuration validation failed",
        ),
        S::ConfigValidateError => error(
            "shared.feedback.validation.config.failed",
            "Subscription configuration validation failed",
        ),
        S::ConfigValidateProcessTerminated => Some((
            tr(
                "shared.feedback.validation.config.processTerminated",
                "The validation process was terminated",
            ),
            true,
        )),
        S::ConfigValidateScriptError => error(
            "shared.feedback.validation.script.fileError",
            "Script file error, changes reverted",
        ),
        S::ConfigValidateScriptSyntaxError => error(
            "shared.feedback.validation.script.syntaxError",
            "Script syntax error, changes reverted",
        ),
        S::ConfigValidateScriptMissingMain => error(
            "shared.feedback.validation.script.missingMain",
            "Script error, changes reverted",
        ),
        S::ConfigValidateFileNotFound => error(
            "shared.feedback.validation.script.fileNotFound",
            "File missing, changes reverted",
        ),
        S::ConfigValidateYamlSyntaxError => error(
            "shared.feedback.validation.yaml.syntaxError",
            "YAML syntax error, changes reverted",
        ),
        S::ConfigValidateYamlReadError => error(
            "shared.feedback.validation.yaml.readError",
            "YAML read error, changes reverted",
        ),
        S::ConfigValidateYamlMappingError => error(
            "shared.feedback.validation.yaml.mappingError",
            "YAML mapping error, changes reverted",
        ),
        S::ConfigValidateMergeSyntaxError => error(
            "shared.feedback.validation.merge.syntaxError",
            "Merge file syntax error, changes reverted",
        ),
        S::ConfigValidateMergeMappingError => error(
            "shared.feedback.validation.merge.mappingError",
            "Merge file mapping error, changes reverted",
        ),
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
    if cmd::take_core_fallback_notice() {
        notices.push((
            tr(
                "settings.feedback.notifications.clash.coreFallback",
                "Mihomo Alpha is no longer bundled with the app, so the core was switched back to Mihomo.",
            ),
            false,
        ));
    }
    notices
}

#[cfg(test)]
mod tests {
    use super::*;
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
