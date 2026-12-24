//! Settings shares the same long-lived editors between the overview, search and Home.
mod catalog;
mod layout;
mod search;

use gpui::{
    AnyView, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    ScrollHandle, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::{
    ActiveTheme as _, WindowExt as _,
    input::{Editor, EditorState, InputEvent, InputState},
};

use super::{
    backups::{Backups, Section as Backup},
    caption,
    core_settings::{CoreSettings, Section as Core, UpdateAvailable},
    kit::{self, tr},
    network_settings::{NetworkSettings, Section as Network},
    preferences::{Preferences, Section as Preference},
    verge_import,
};
use crate::{cmd, feat::ClashVergeSummary};
use gpui_component::select::{Select, SelectDelegate, SelectItem, SelectState};
use search::Search;

pub(super) fn select<D>(state: &Entity<SelectState<D>>, width: f32, enabled: bool, cx: &gpui::App) -> gpui::Div
where
    D: SelectDelegate + 'static,
    <D::Item as SelectItem>::Value: PartialEq + Clone,
{
    div().flex_shrink_0().w(px(width)).h(px(38.)).child(
        Select::new(state)
            .appearance(false)
            .text_color(if enabled {
                cx.theme().foreground
            } else {
                cx.theme().muted_foreground
            })
            .disabled(!enabled)
            .icon(gpui_component::Icon::empty().path("material/ArrowDropDown.svg"))
            .menu_max_h(px(320.))
            .menu_width(px(width.max(170.)))
            .h(px(38.))
            .text_size(px(16.))
            .pl(px(13.))
            .pr(px(10.))
            .rounded(px(4.))
            .border_1()
            .border_color(cx.theme().foreground.opacity(0.23)),
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Panel {
    Network(Network),
    Preference(Preference),
    Core(Core),
    Backup(Backup),
    Runtime,
}

pub(super) struct Settings {
    preferences: Entity<Preferences>,
    network: Entity<NetworkSettings>,
    core: Entity<CoreSettings>,
    backups: Option<Entity<Backups>>,
    verge_source: Option<ClashVergeSummary>,
    active: Option<Panel>,
    scroll: ScrollHandle,
    wheel: super::wheel::Wheel,
    search: Search,
}

pub(super) fn destinations(query: &str) -> impl Iterator<Item = (&'static str, String, String)> {
    catalog::search(query)
        .into_iter()
        .map(|entry| (entry.key, entry.title, entry.path))
}

impl Settings {
    pub(super) fn focus_search(&self, window: &mut Window, cx: &mut Context<Self>) {
        cx.focus_view(&self.search.input, window);
    }

    pub(super) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let preferences = cx.new(|cx| Preferences::new(window, cx));
        let network = cx.new(|cx| NetworkSettings::new(window, cx));
        let core = cx.new(CoreSettings::new);
        cx.observe(&preferences, |_, _, cx| cx.notify()).detach();
        cx.observe(&network, |_, _, cx| cx.notify()).detach();
        cx.observe(&core, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(&core, window, |this, _, _: &UpdateAvailable, window, cx| {
            if this.active.is_none() {
                this.open(Panel::Core(Core::Update), window, cx);
            }
        })
        .detach();
        let input = cx.new(|cx| InputState::new(window, cx));
        cx.subscribe_in(&input, window, |this, input, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.search.change(input.read(cx).value().to_string(), &this.scroll);
            }
            cx.notify();
        })
        .detach();
        let this = Self {
            preferences,
            network,
            core,
            backups: None,
            verge_source: None,
            active: None,
            scroll: ScrollHandle::new(),
            wheel: Default::default(),
            search: Search::new(input),
        };
        this.refresh_verge_source(cx);
        this
    }

    fn refresh_verge_source(&self, cx: &Context<Self>) {
        kit::run(
            cx,
            async { Ok(cmd::detect_clash_verge_source().await) },
            |view, result, _| {
                if let Ok(source) = result {
                    view.verge_source = source;
                }
            },
        );
    }

    pub(super) fn open_verge_import(&self, summary: ClashVergeSummary, window: &mut Window, cx: &mut Context<Self>) {
        if self.active.is_some() {
            return;
        }
        verge_import::open(summary, false, window, cx);
    }

    pub(super) fn suspend(&self, cx: &mut Context<Self>) {
        self.network.update(cx, |network, _| network.suspend());
    }

    // Workspace calls this once on navigation, including the first visit.
    pub(super) fn refresh(&self, cx: &mut Context<Self>) {
        self.preferences.update(cx, Preferences::refresh);
        self.network.update(cx, NetworkSettings::refresh);
        self.core.update(cx, CoreSettings::refresh);
        self.refresh_verge_source(cx);
        if matches!(self.active, Some(Panel::Backup(_)))
            && let Some(backups) = &self.backups
        {
            backups.update(cx, Backups::refresh);
        }
    }

    pub(super) fn open_core(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open(Panel::Core(Core::Core), window, cx);
    }

    pub(super) fn open_themes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.preferences.update(cx, Preferences::refresh);
        self.open(Panel::Preference(Preference::Theme), window, cx);
    }

    pub(super) fn open_update(&mut self, version: String, window: &mut Window, cx: &mut Context<Self>) {
        self.core.update(cx, |core, cx| core.offer_update(version, cx));
        self.open(Panel::Core(Core::Update), window, cx);
    }

    pub(super) fn open_system(&mut self, tun: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.open(
            Panel::Network(if tun { Network::Tun } else { Network::Sysproxy }),
            window,
            cx,
        );
    }

    pub(super) fn open_test_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.preferences.update(cx, Preferences::refresh);
        self.open(Panel::Preference(Preference::Misc), window, cx);
    }

    fn open(&mut self, panel: Panel, window: &mut Window, cx: &mut Context<Self>) {
        if self.active.is_some() {
            return;
        }
        let (view, title, width, height): (AnyView, String, f32, f32) = match panel {
            Panel::Network(section) => {
                self.network.update(cx, |view, cx| view.select(section, cx));
                let (width, height) = section.dimensions();
                (self.network.clone().into(), section.title(), width, height)
            }
            Panel::Preference(section) => {
                self.preferences
                    .update(cx, |view, cx| view.select_section(section, window, cx));
                let (width, height) = section.dimensions();
                (self.preferences.clone().into(), section.title(), width, height)
            }
            Panel::Core(section) => {
                self.core.update(cx, |view, cx| view.select(section, cx));
                let (width, height) = section.dimensions();
                (self.core.clone().into(), section.title(), width, height)
            }
            Panel::Backup(section) => {
                let backups = match &self.backups {
                    Some(view) => {
                        view.update(cx, Backups::refresh);
                        view.clone()
                    }
                    None => {
                        let view = cx.new(|cx| Backups::new(window, cx));
                        self.backups = Some(view.clone());
                        view
                    }
                };
                backups.update(cx, |view, cx| view.select(section, cx));
                (backups.into(), section.title(), 600., 560.)
            }
            Panel::Runtime => {
                let runtime = cx.new(|cx| RuntimeConfig::new(window, cx));
                (
                    runtime.into(),
                    format!(
                        "{} · {}",
                        tr(
                            "settings.components.verge.advanced.fields.runtimeConfig",
                            "Runtime Config"
                        ),
                        tr("shared.labels.readOnly", "Read Only")
                    ),
                    900.,
                    680.,
                )
            }
        };
        self.active = Some(panel);
        let page = cx.weak_entity();
        window.open_dialog(cx, move |dialog, window, cx| {
            let page = page.clone();
            let available = window.viewport_size();
            // Centering leaves equal space above and below, next to 78 for the title and padding.
            let under_caption = px(width) > available.width - px(caption::WIDTH * 2.);
            let margins = if under_caption { caption::CLEARANCE } else { 0. }.max(35.) * 2.;
            dialog
                .centered()
                .entrance(gpui_component::dialog::DialogEntrance::Fade)
                .w(px(width).min(available.width - px(40.)))
                .title(
                    div()
                        .text_size(px(20.))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .child(title.clone()),
                )
                .bg(cx.theme().background)
                .child(
                    div()
                        .w_full()
                        .h(px(height).min((available.height - px(78. + margins)).max(px(100.))))
                        .overflow_hidden()
                        .child(view.clone()),
                )
                .on_close(move |_, window, cx| {
                    let _ = page.update(cx, |this, cx| {
                        if matches!(this.active, Some(Panel::Network(_))) {
                            this.network.update(cx, |network, _| network.close_editor());
                        }
                        this.active = None;
                        if this.search.showing_results() {
                            cx.focus_view(&this.search.input, window);
                        }
                        cx.notify();
                    });
                })
        });
        cx.notify();
    }
}

impl Render for Settings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.search.update_language();
        let actions = self.header(window, cx);
        let body = if self.search.showing_results() {
            self.results(cx).into_any_element()
        } else {
            let area = div()
                .id("settings-scroll")
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .on_scroll(self.wheel.listener(&self.scroll, cx))
                .child(self.cards(window, cx));
            kit::scroll_frame(area, &self.scroll).size_full().into_any_element()
        };
        kit::page(tr("settings.page.title", "Settings"), actions, body, cx).on_key_down(cx.listener(Self::on_page_key))
    }
}

struct RuntimeConfig {
    editor: Entity<EditorState>,
    status: Option<String>,
}

impl RuntimeConfig {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("yaml")
                .line_number(true)
                .soft_wrap(true)
        });
        kit::run(
            cx,
            async { Ok(crate::cmd::get_runtime_yaml().await?) },
            |view, result, _| match result {
                Ok(yaml) => view.status = Some(yaml),
                Err(err) => view.status = Some(format!("# {err}")),
            },
        );
        Self {
            editor,
            status: Some(tr("shared.statuses.loading", "Loading...")),
        }
    }
}

impl Render for RuntimeConfig {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(value) = self.status.take() {
            self.editor.update(cx, |editor, cx| editor.set_value(value, window, cx));
        }
        Editor::new(&self.editor).readonly(true).size_full()
    }
}
