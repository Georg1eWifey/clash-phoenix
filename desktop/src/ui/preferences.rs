mod appearance;
mod fields;
mod general;
pub(super) mod interaction;
mod model;
mod theme;
mod widgets;

use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
};

use gpui::{
    AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement, Keystroke, ParentElement as _,
    Render, ScrollHandle, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    ActiveTheme as _, IndexPath,
    input::{InputEvent, InputState},
    select::{SelectEvent, SelectState},
};

use crate::{
    cmd,
    config::{ClashInfo, Config, IVerge, IVergeTestItem},
    ui::kit,
    utils::dirs,
};

use self::{
    fields::{Choice, InputKey, Toggle},
    model::{
        DEFAULT_WEB_UI_LIST, HotkeyValidationError, PreferencesSnapshot, SelectOption, TestItemModel, TrayIconKind,
        TrayIconPaths, WebUiUrlError, build_icon_info, default_menu_order, default_test_items, expand_web_ui_url,
        extract_icon_timestamp, format_template, is_valid_http_url, keystroke_to_hotkey, serialize_hotkeys_list,
        validate_hotkeys_map,
    },
    theme::SchemeEditor,
};

type SelectEntity = Entity<SelectState<Vec<SelectOption>>>;
type CopyField = Rc<dyn Fn(&mut PreferencesSnapshot, &PreferencesSnapshot)>;

/// Result of a config reload: the persisted snapshot plus custom tray icon files on disk.
struct Loaded {
    snapshot: PreferencesSnapshot,
    icons: TrayIconPaths,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Section {
    Theme,
    Layout,
    Misc,
    Hotkey,
    WebUi,
    Lite,
}

impl Section {
    pub(super) fn title(self) -> String {
        match self {
            Self::Theme => kit::tr("settings.components.verge.theme.title", "Theme Setting"),
            Self::Layout => kit::tr("settings.components.verge.layout.title", "Layout Setting"),
            Self::Misc => kit::tr("settings.modals.misc.title", "Miscellaneous"),
            Self::Hotkey => kit::tr("settings.modals.hotkey.title", "Hotkey Setting"),
            Self::WebUi => kit::tr("settings.modals.webUI.title", "Web UI"),
            Self::Lite => kit::tr("settings.modals.liteMode.title", "LightWeight Mode Settings"),
        }
    }

    pub(super) const fn dimensions(self) -> (f32, f32) {
        match self {
            Self::Theme => (640., 560.),
            Self::Layout | Self::Misc => (620., 610.),
            Self::Hotkey => (580., 525.),
            Self::WebUi => (680., 420.),
            Self::Lite => (500., 235.),
        }
    }
}

pub(super) struct Controls {
    pub auto_launch: gpui::Stateful<gpui::Div>,
    pub silent_start: gpui::Stateful<gpui::Div>,
    pub start_without_proxy: gpui::Stateful<gpui::Div>,
    pub language: gpui::AnyElement,
    pub start_page: gpui::AnyElement,
    pub logo: gpui::AnyElement,
    pub env: gpui::AnyElement,
    pub copy: gpui_component::button::Button,
    pub theme: String,
    pub tray: Option<gpui::AnyElement>,
    pub script: gpui::Div,
}

/// The overview and preference dialogs share one draft.
///
/// `saved` mirrors the last confirmed Verge config. `draft` is what the controls show:
/// it is updated optimistically and kept for fields with patches in flight, so a reload
/// never clobbers an unconfirmed change. Replies from superseded patches or reloads are
/// discarded by generation checks.
pub(crate) struct Preferences {
    section: Section,
    scroll: ScrollHandle,
    wheel: super::wheel::Wheel,
    loaded: bool,
    load_error: Option<String>,
    load_gen: u64,
    saved: PreferencesSnapshot,
    draft: PreferencesSnapshot,
    patch_gen: u64,
    /// Counts finished patches: a reload that started before one of them read an older config.
    settled: u64,
    inflight: HashMap<&'static str, (u64, CopyField)>,

    selects: Vec<(Choice, SelectEntity)>,
    select_language: String,
    inputs: HashMap<InputKey, Entity<InputState>>,
    dirty_inputs: HashSet<InputKey>,
    input_errors: HashMap<InputKey, String>,
    needs_sync: bool,

    hotkey_focus: FocusHandle,
    recording: Option<&'static str>,
    /// Alive while recording, so shortcuts bound by the dialog or the app can be recorded too.
    recorder: Option<Subscription>,

    icon_paths: TrayIconPaths,
    icon_busy: Option<TrayIconKind>,

    theme_error: Option<String>,
    overrides_open: bool,
    scheme_editor: Option<SchemeEditor>,
    scheme_base: SelectEntity,
    /// The card arrow keys move from, which is not always the scheme in use.
    scheme_cursor: String,
    scheme_reveal: Rc<Cell<bool>>,
    scheme_focus: FocusHandle,
    /// Focused with the next frame, for results that arrive without a window.
    focus_next: Option<InputKey>,

    web_ui_editing: Option<usize>,
    web_ui_error: Option<String>,

    test_editing: Option<usize>,
    test_form_open: bool,
    test_error: Option<String>,

    busy: HashSet<&'static str>,
    _subscriptions: Vec<Subscription>,
}

impl Preferences {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let draft = PreferencesSnapshot::default();
        let mut subscriptions = Vec::new();

        let mut selects = Vec::new();
        for choice in Choice::selects() {
            let options = choice.options();
            let index = options
                .iter()
                .position(|option| option.value == choice.get(&draft))
                .map(|ix| IndexPath::default().row(ix));
            let state = cx.new(|cx| SelectState::new(options, index, window, cx));
            subscriptions.push(cx.subscribe_in(
                &state,
                window,
                move |this, _, event: &SelectEvent<Vec<SelectOption>>, _window, cx| {
                    let SelectEvent::Confirm(Some(value)) = event else {
                        return;
                    };
                    this.set_choice(choice, value, cx);
                },
            ));
            selects.push((choice, state));
        }

        let mut inputs = HashMap::new();
        for key in InputKey::all() {
            let initial = key.synced_value(&draft).unwrap_or_default();
            let placeholder = key.placeholder(&draft.theme_mode, cx.theme().is_dark());
            let state = cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(initial)
                    .placeholder(placeholder)
            });
            subscriptions.push(cx.subscribe_in(
                &state,
                window,
                move |this, state: &Entity<InputState>, event: &InputEvent, window, cx| {
                    this.on_input_event(key, state, event, window, cx);
                },
            ));
            inputs.insert(key, state);
        }

        let scheme_base = cx.new(|cx| SelectState::new(Vec::new(), None, window, cx));
        subscriptions.push(cx.subscribe_in(
            &scheme_base,
            window,
            |this, _, event: &SelectEvent<Vec<SelectOption>>, window, cx| {
                if let SelectEvent::Confirm(Some(id)) = event {
                    this.start_from(id, window, cx);
                }
            },
        ));

        Self {
            section: Section::Theme,
            scroll: ScrollHandle::new(),
            wheel: Default::default(),
            loaded: false,
            load_error: None,
            load_gen: 0,
            select_language: draft.language.clone(),
            saved: draft.clone(),
            draft,
            patch_gen: 0,
            settled: 0,
            inflight: HashMap::new(),
            selects,
            inputs,
            dirty_inputs: HashSet::new(),
            input_errors: HashMap::new(),
            needs_sync: false,
            hotkey_focus: cx.focus_handle(),
            recording: None,
            recorder: None,
            icon_paths: TrayIconPaths::default(),
            icon_busy: None,
            theme_error: None,
            overrides_open: false,
            scheme_editor: None,
            scheme_base,
            scheme_cursor: String::new(),
            scheme_reveal: Rc::default(),
            scheme_focus: cx.focus_handle().tab_stop(true),
            focus_next: None,
            web_ui_editing: None,
            web_ui_error: None,
            test_editing: None,
            test_form_open: false,
            test_error: None,
            busy: HashSet::new(),
            _subscriptions: subscriptions,
        }
    }

    /// Reload the persisted config. Drafts with pending patches or unsaved input survive.
    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        self.load_gen = self.load_gen.wrapping_add(1);
        let generation = self.load_gen;
        let settled = self.settled;
        kit::run(
            cx,
            async move {
                let verge = Config::verge().await.latest_arc();
                let snapshot = PreferencesSnapshot::from_verge(&verge);
                let icons = tokio::task::spawn_blocking(load_icon_paths).await.unwrap_or_default();
                Ok(Loaded { snapshot, icons })
            },
            move |this, result, cx| {
                if generation != this.load_gen {
                    return;
                }
                if settled != this.settled {
                    this.refresh(cx);
                    return;
                }
                match result {
                    Ok(loaded) => this.apply_loaded(loaded),
                    Err(err) => this.load_error = Some(err.to_string()),
                }
            },
        );
    }

    pub(super) fn select_section(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        self.section = section;
        self.stop_recording();
        self.scroll.set_offset(gpui::point(px(0.), px(0.)));
        interaction::forget_located(cx);
        self.focus_next = None;
        if section == Section::Theme {
            self.open_theme(window, cx);
        }
        cx.notify();
    }

    /// Scroll the editor just opened to the row a settings search found.
    pub(super) fn locate(&mut self, title: String, fallback: Option<String>, cx: &mut Context<Self>) {
        if self.section == Section::Theme {
            self.locate_theme(&title);
        }
        interaction::locate(title, fallback, &self.scroll, cx);
        cx.notify();
    }

    fn apply_loaded(&mut self, loaded: Loaded) {
        let mut draft = loaded.snapshot.clone();
        for (_, copy) in self.inflight.values() {
            copy(&mut draft, &self.draft);
        }
        self.saved = loaded.snapshot;
        self.draft = draft;
        self.icon_paths = loaded.icons;
        self.loaded = true;
        self.load_error = None;
        self.needs_sync = true;
    }

    /// Persist one field. The caller has already written the new value into `draft`;
    /// `copy` moves that field between snapshots for confirm, revert and reload merging.
    fn commit(
        &mut self,
        key: &'static str,
        copy: impl Fn(&mut PreferencesSnapshot, &PreferencesSnapshot) + 'static,
        payload: IVerge,
        cx: &mut Context<Self>,
    ) {
        self.commit_then(key, copy, payload, |_, _, _| {}, cx);
    }

    /// `commit`, then hand the failure message, if any, to `done`.
    fn commit_then(
        &mut self,
        key: &'static str,
        copy: impl Fn(&mut PreferencesSnapshot, &PreferencesSnapshot) + 'static,
        payload: IVerge,
        done: impl FnOnce(&mut Self, Option<String>, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.patch_gen = self.patch_gen.wrapping_add(1);
        let generation = self.patch_gen;
        let copy: CopyField = Rc::new(copy);
        self.inflight.insert(key, (generation, Rc::clone(&copy)));
        kit::run(
            cx,
            async move {
                cmd::patch_verge_config(payload).await?;
                Ok(())
            },
            move |this, result, cx| {
                this.settled = this.settled.wrapping_add(1);
                if this.inflight.get(key).map(|(g, _)| *g) != Some(generation) {
                    return;
                }
                this.inflight.remove(key);
                let error = match result {
                    Ok(()) => {
                        copy(&mut this.saved, &this.draft);
                        None
                    }
                    Err(err) => {
                        copy(&mut this.draft, &this.saved);
                        this.needs_sync = true;
                        let message = err.to_string();
                        kit::error(&message);
                        Some(message)
                    }
                };
                done(this, error, cx);
            },
        );
        cx.notify();
    }

    fn is_pending(&self, key: &str) -> bool {
        self.inflight.contains_key(key)
    }

    fn set_toggle(&mut self, toggle: Toggle, value: bool, cx: &mut Context<Self>) {
        if toggle.get(&self.draft) == value {
            return;
        }
        toggle.set(&mut self.draft, value);
        self.commit(
            toggle.key(),
            move |dst, src| toggle.set(dst, toggle.get(src)),
            toggle.payload(value),
            cx,
        );
    }

    fn set_choice(&mut self, choice: Choice, value: &str, cx: &mut Context<Self>) {
        if choice.get(&self.draft) == value || !choice.options().iter().any(|o| o.value == value) {
            return;
        }
        let Some(payload) = choice.payload(value) else {
            return;
        };
        choice.set(&mut self.draft, value);
        self.commit(
            choice.key(),
            move |dst, src| choice.set(dst, &choice.get(src)),
            payload,
            cx,
        );
    }

    fn input_value(&self, key: InputKey, cx: &gpui::App) -> String {
        self.inputs
            .get(&key)
            .map_or_default(|state| state.read(cx).value().to_string())
    }

    fn set_input(&self, key: InputKey, value: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(state) = self.inputs.get(&key) {
            state.update(cx, |input, cx| input.set_value(value, window, cx));
        }
    }

    fn on_input_event(
        &mut self,
        key: InputKey,
        state: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => {
                let raw = state.read(cx).value().to_string();
                if let Some(synced) = key.synced_value(&self.draft) {
                    if raw.trim() == synced.trim() {
                        self.dirty_inputs.remove(&key);
                    } else {
                        self.dirty_inputs.insert(key);
                    }
                }
                self.input_errors.remove(&key);
                if key.is_theme() {
                    self.theme_error = None;
                }
                match key {
                    InputKey::WebUi => self.web_ui_error = None,
                    InputKey::TestName | InputKey::TestUrl | InputKey::TestIcon => self.test_error = None,
                    InputKey::SchemeName | InputKey::SchemeHex => self.on_scheme_input(key, &raw),
                    InputKey::SchemeFilter => self.scroll.set_offset(gpui::point(px(0.), px(0.))),
                    _ => {}
                }
                cx.notify();
            }
            InputEvent::PressEnter { .. } => match key {
                InputKey::WebUi => self.submit_web_ui(window, cx),
                InputKey::TestName | InputKey::TestUrl | InputKey::TestIcon => self.submit_test(window, cx),
                InputKey::SchemeName | InputKey::SchemeHex => self.save_scheme(cx),
                InputKey::SchemeFilter => self.pick_scheme(cx),
                key if key.is_theme() => self.save_theme(cx),
                key => self.commit_input(key, window, cx),
            },
            InputEvent::Blur => {
                if key.commits_on_blur() {
                    self.commit_input(key, window, cx);
                }
            }
            InputEvent::Focus => {}
        }
    }

    /// Validate and persist a single-value text input (numbers and the latency URL).
    fn commit_input(&mut self, key: InputKey, window: &mut Window, cx: &mut Context<Self>) {
        if !self.dirty_inputs.contains(&key) {
            return;
        }
        let raw = self.input_value(key, cx);
        match key.apply(&mut self.draft, &raw) {
            Ok(Some(payload)) => {
                self.dirty_inputs.remove(&key);
                self.input_errors.remove(&key);
                self.commit(key.patch_key(), move |dst, src| key.copy(dst, src), payload, cx);
            }
            Ok(None) => {
                self.dirty_inputs.remove(&key);
                self.input_errors.remove(&key);
            }
            Err(message) => {
                self.input_errors.insert(key, message);
                cx.notify();
                return;
            }
        }
        if let Some(value) = key.synced_value(&self.draft) {
            self.set_input(key, value, window, cx);
        }
        cx.notify();
    }

    /// Push draft values into widgets that are not being edited.
    fn sync_widgets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.needs_sync {
            return;
        }
        self.needs_sync = false;
        let rebuild = self.select_language != self.saved.language;
        if rebuild {
            self.select_language = self.saved.language.clone();
        }
        for (choice, state) in &self.selects {
            let value = choice.get(&self.draft);
            let options = rebuild.then(|| choice.options());
            state.update(cx, |select, cx| {
                if let Some(options) = options {
                    select.set_items(options, window, cx);
                }
                select.set_selected_value(&value, window, cx);
            });
        }
        let keys: Vec<InputKey> = self.inputs.keys().copied().collect();
        let dark = cx.theme().is_dark();
        for key in keys {
            if key.is_theme() || key == InputKey::SchemeFilter {
                let placeholder = key.placeholder(&self.draft.theme_mode, dark);
                self.input(key)
                    .update(cx, |input, cx| input.set_placeholder(placeholder, window, cx));
            }
            if self.dirty_inputs.contains(&key) {
                continue;
            }
            if let Some(value) = key.synced_value(&self.draft)
                && self.input_value(key, cx) != value
            {
                self.set_input(key, value, window, cx);
            }
        }
        cx.notify();
    }

    fn run_action(
        &mut self,
        key: &'static str,
        work: impl Future<Output = anyhow::Result<()>> + Send + 'static,
        success: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if !self.busy.insert(key) {
            return;
        }
        kit::run(cx, work, move |this, result, _cx| {
            this.busy.remove(key);
            match result {
                Ok(()) => {
                    if let Some(message) = success {
                        kit::notice(message);
                    }
                }
                Err(err) => kit::error(err),
            }
        });
        cx.notify();
    }

    // MARK: Startup script

    fn browse_startup_script(&mut self, cx: &mut Context<Self>) {
        if !self.busy.insert("startup_script_pick") {
            return;
        }
        kit::run(
            cx,
            async move {
                let picked = rfd::AsyncFileDialog::new()
                    .add_filter("Shell Script", &["sh", "bat", "ps1"])
                    .pick_file()
                    .await;
                Ok(picked.map(|file| file.path().to_string_lossy().into_owned()))
            },
            |this, result, cx| {
                this.busy.remove("startup_script_pick");
                match result {
                    Ok(Some(path)) => this.set_startup_script(path, cx),
                    Ok(None) => {}
                    Err(err) => kit::error(err),
                }
            },
        );
        cx.notify();
    }

    fn set_startup_script(&mut self, path: String, cx: &mut Context<Self>) {
        if self.draft.startup_script == path {
            return;
        }
        self.draft.startup_script = path.clone();
        self.commit(
            "startup_script",
            |dst, src| dst.startup_script = src.startup_script.clone(),
            IVerge {
                startup_script: Some(path.into()),
                ..IVerge::default()
            },
            cx,
        );
    }

    // MARK: Hotkeys

    fn start_recording(&mut self, func: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        if self.recording == Some(func) {
            self.stop_recording();
        } else {
            self.recording = Some(func);
            self.hotkey_focus.focus(window, cx);
            // Key bindings run before key listeners: Escape would close the dialog and Tab
            // would move focus before a listener here saw them.
            let view = cx.weak_entity();
            self.recorder = Some(cx.intercept_keystrokes(move |event, window, cx| {
                let _ = view.update(cx, |this, cx| this.record(&event.keystroke, window, cx));
            }));
        }
        cx.notify();
    }

    fn stop_recording(&mut self) {
        self.recording = None;
        self.recorder = None;
    }

    fn record(&mut self, keystroke: &Keystroke, window: &Window, cx: &mut Context<Self>) {
        let Some(func) = self.recording else {
            return;
        };
        // The dialog was closed or another control took over.
        if !self.hotkey_focus.is_focused(window) {
            self.stop_recording();
            cx.notify();
            return;
        }
        let plain = !keystroke.modifiers.modified();
        let combo = match keystroke.key.as_str() {
            "escape" if plain => None,
            "backspace" | "delete" if plain => Some(String::new()),
            _ => match keystroke_to_hotkey(keystroke) {
                Some(combo) => Some(combo),
                // A modifier held on its own, or a key that cannot be registered.
                None => return,
            },
        };
        cx.stop_propagation();
        self.stop_recording();
        if let Some(combo) = combo {
            self.set_hotkey(func, combo, cx);
        }
        cx.notify();
    }

    fn set_hotkey(&mut self, func: &'static str, combo: String, cx: &mut Context<Self>) {
        let mut map = self.draft.hotkeys.clone();
        if combo.is_empty() {
            map.remove(func);
        } else {
            map.insert(func, combo);
        }
        if map == self.draft.hotkeys {
            cx.notify();
            return;
        }
        if let Err(err) = validate_hotkeys_map(&map) {
            let message = match err {
                HotkeyValidationError::Invalid { combo, .. } => {
                    format!(
                        "{}: {combo}",
                        kit::tr("settings.modals.hotkey.errors.invalid", "Invalid hotkey")
                    )
                }
                HotkeyValidationError::Duplicate { combo } => format!(
                    "{}: {combo}",
                    kit::tr("settings.modals.hotkey.errors.duplicate", "Hotkey already in use")
                ),
            };
            kit::error(message);
            cx.notify();
            return;
        }
        let list = serialize_hotkeys_list(&map, &self.draft.extra_hotkeys);
        self.draft.hotkeys = map;
        self.commit(
            "hotkeys",
            |dst, src| {
                dst.hotkeys = src.hotkeys.clone();
                dst.extra_hotkeys = src.extra_hotkeys.clone();
            },
            IVerge {
                hotkeys: Some(list),
                ..IVerge::default()
            },
            cx,
        );
    }

    fn clear_all_hotkeys(&mut self, cx: &mut Context<Self>) {
        if self.draft.hotkeys.is_empty() {
            return;
        }
        let list = serialize_hotkeys_list(&Default::default(), &self.draft.extra_hotkeys);
        self.draft.hotkeys.clear();
        self.commit(
            "hotkeys",
            |dst, src| {
                dst.hotkeys = src.hotkeys.clone();
                dst.extra_hotkeys = src.extra_hotkeys.clone();
            },
            IVerge {
                hotkeys: Some(list),
                ..IVerge::default()
            },
            cx,
        );
    }

    // MARK: Navigation order and home cards

    fn move_menu_item(&mut self, index: usize, up: bool, cx: &mut Context<Self>) {
        let target = if up { index.checked_sub(1) } else { Some(index + 1) };
        let Some(target) = target.filter(|t| *t < self.draft.menu_order.len()) else {
            return;
        };
        let mut order = self.draft.menu_order.clone();
        order.swap(index, target);
        self.set_menu_order(order, cx);
    }

    fn set_menu_order(&mut self, order: Vec<String>, cx: &mut Context<Self>) {
        if order == self.draft.menu_order {
            return;
        }
        let payload: Vec<_> = order.iter().map(|path| path.as_str().into()).collect();
        self.draft.menu_order = order;
        self.commit(
            "menu_order",
            |dst, src| dst.menu_order = src.menu_order.clone(),
            IVerge {
                menu_order: Some(payload),
                ..IVerge::default()
            },
            cx,
        );
    }

    fn reset_menu_order(&mut self, cx: &mut Context<Self>) {
        self.set_menu_order(default_menu_order(), cx);
    }

    fn set_home_card(&mut self, key: &'static str, visible: bool, cx: &mut Context<Self>) {
        let mut cards = self.draft.home_cards.clone();
        cards.insert(key.to_owned(), serde_json::Value::Bool(visible));
        if cards == self.draft.home_cards {
            return;
        }
        let payload = serde_json::Value::Object(cards.clone());
        self.draft.home_cards = cards;
        self.commit(
            "home_cards",
            |dst, src| dst.home_cards = src.home_cards.clone(),
            IVerge {
                home_cards: Some(payload),
                ..IVerge::default()
            },
            cx,
        );
    }

    // MARK: Tray icons

    fn set_tray_icon_flag(&mut self, kind: TrayIconKind, enabled: bool, cx: &mut Context<Self>) {
        if self.draft.tray_icon_enabled(kind) == enabled {
            return;
        }
        self.draft.set_tray_icon_enabled(kind, enabled);
        let payload = match kind {
            TrayIconKind::Common => IVerge {
                common_tray_icon: Some(enabled),
                ..IVerge::default()
            },
            TrayIconKind::SysProxy => IVerge {
                sysproxy_tray_icon: Some(enabled),
                ..IVerge::default()
            },
            TrayIconKind::Tun => IVerge {
                tun_tray_icon: Some(enabled),
                ..IVerge::default()
            },
        };
        self.commit(
            kind.patch_key(),
            move |dst, src| dst.set_tray_icon_enabled(kind, src.tray_icon_enabled(kind)),
            payload,
            cx,
        );
    }

    fn browse_tray_icon(&mut self, kind: TrayIconKind, cx: &mut Context<Self>) {
        if self.icon_busy.is_some() {
            return;
        }
        self.icon_busy = Some(kind);
        let name = kind.as_str();
        let previous = self
            .icon_paths
            .get(kind)
            .map_or_default(|path| extract_icon_timestamp(path, name));
        kit::run(
            cx,
            async move {
                let Some(file) = rfd::AsyncFileDialog::new()
                    .add_filter("Tray Icon Image", &["png", "ico"])
                    .pick_file()
                    .await
                else {
                    return Ok(None);
                };
                let source = file.path().to_string_lossy().into_owned();
                let current = chrono::Utc::now().timestamp_millis().to_string();
                let info = build_icon_info(name, &previous, &current)?;
                let copied = cmd::copy_icon_file(source, info).await?;
                Ok(Some(copied))
            },
            move |this, result, cx| {
                this.icon_busy = None;
                match result {
                    Ok(Some(path)) => {
                        this.icon_paths.set(kind, Some(path));
                        this.set_tray_icon_flag(kind, true, cx);
                    }
                    Ok(None) => {}
                    Err(err) => kit::error(err),
                }
            },
        );
        cx.notify();
    }

    // MARK: Web dashboards

    fn submit_web_ui(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.input_value(InputKey::WebUi, cx);
        let value = raw.trim().to_owned();
        if let Err(message) = validate_web_ui_template(&value) {
            self.web_ui_error = Some(message);
            cx.notify();
            return;
        }
        let mut list = self.draft.web_ui_list.clone();
        let duplicate = list
            .iter()
            .enumerate()
            .any(|(ix, item)| item == &value && Some(ix) != self.web_ui_editing);
        if duplicate {
            self.web_ui_error = Some(kit::tr(
                "settings.modals.webUI.errors.duplicate",
                "This URL is already in the list",
            ));
            cx.notify();
            return;
        }
        match self.web_ui_editing.filter(|ix| *ix < list.len()) {
            Some(ix) => list[ix] = value,
            None => list.push(value),
        }
        self.web_ui_editing = None;
        self.web_ui_error = None;
        self.set_input(InputKey::WebUi, String::new(), window, cx);
        self.set_web_ui_list(list, cx);
    }

    fn edit_web_ui(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(value) = self.draft.web_ui_list.get(index).cloned() else {
            return;
        };
        self.web_ui_editing = Some(index);
        self.web_ui_error = None;
        self.set_input(InputKey::WebUi, value, window, cx);
        if let Some(state) = self.inputs.get(&InputKey::WebUi) {
            state.update(cx, |input, cx| input.focus(window, cx));
        }
        cx.notify();
    }

    fn cancel_web_ui_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.web_ui_editing = None;
        self.web_ui_error = None;
        self.set_input(InputKey::WebUi, String::new(), window, cx);
        cx.notify();
    }

    fn delete_web_ui(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= self.draft.web_ui_list.len() {
            return;
        }
        let mut list = self.draft.web_ui_list.clone();
        list.remove(index);
        match self.web_ui_editing {
            Some(ix) if ix == index => self.web_ui_editing = None,
            Some(ix) if ix > index => self.web_ui_editing = Some(ix - 1),
            _ => {}
        }
        self.set_web_ui_list(list, cx);
    }

    fn reset_web_ui(&mut self, cx: &mut Context<Self>) {
        self.web_ui_editing = None;
        self.set_web_ui_list(DEFAULT_WEB_UI_LIST.iter().map(|s| (*s).to_owned()).collect(), cx);
    }

    fn set_web_ui_list(&mut self, list: Vec<String>, cx: &mut Context<Self>) {
        if list == self.draft.web_ui_list {
            cx.notify();
            return;
        }
        let payload: Vec<_> = list.iter().map(|s| s.as_str().into()).collect();
        self.draft.web_ui_list = list;
        self.commit(
            "web_ui_list",
            |dst, src| dst.web_ui_list = src.web_ui_list.clone(),
            IVerge {
                web_ui_list: Some(payload),
                ..IVerge::default()
            },
            cx,
        );
    }

    fn open_web_ui(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(template) = self.draft.web_ui_list.get(index).cloned() else {
            return;
        };
        if !self.busy.insert("web_ui_open") {
            return;
        }
        kit::run(
            cx,
            async move {
                let info = cmd::get_clash_info().await.ok();
                match expand_web_ui_url(&template, info.as_ref()) {
                    Ok(url) => {
                        open::that(url)?;
                        Ok(None)
                    }
                    Err(err) => Ok(Some(err)),
                }
            },
            |this, result, _cx| {
                this.busy.remove("web_ui_open");
                // Translations live on the UI thread, so map errors here rather than in the task.
                let message = match result {
                    Ok(None) => return,
                    Ok(Some(WebUiUrlError::ClashInfoUnavailable)) => kit::tr(
                        "settings.modals.webUI.errors.clashInfoUnavailable",
                        "Core connection information is unavailable",
                    ),
                    Ok(Some(WebUiUrlError::InvalidServer(server))) => format_template(
                        &kit::tr(
                            "settings.modals.webUI.errors.invalidServer",
                            "The core server address \"{{server}}\" is invalid",
                        ),
                        &[("{{server}}", &server)],
                    ),
                    Ok(Some(WebUiUrlError::Empty | WebUiUrlError::InvalidUrl)) => {
                        kit::tr("settings.modals.webUI.errors.openFailed", "Failed to open Web UI")
                    }
                    Err(err) => format!(
                        "{}: {err}",
                        kit::tr("settings.modals.webUI.errors.openFailed", "Failed to open Web UI")
                    ),
                };
                kit::error(message);
            },
        );
        cx.notify();
    }

    // MARK: Website test list

    fn open_test_form(&mut self, index: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let item = index.and_then(|ix| self.draft.test_list.get(ix).cloned());
        if index.is_some() && item.is_none() {
            return;
        }
        let (name, url, icon) = item.map_or_else(Default::default, |item| (item.name, item.url, item.icon));
        self.set_input(InputKey::TestName, name, window, cx);
        self.set_input(InputKey::TestUrl, url, window, cx);
        self.set_input(InputKey::TestIcon, icon, window, cx);
        self.test_editing = index;
        self.test_form_open = true;
        self.test_error = None;
        if let Some(state) = self.inputs.get(&InputKey::TestName) {
            state.update(cx, |input, cx| input.focus(window, cx));
        }
        cx.notify();
    }

    fn close_test_form(&mut self, cx: &mut Context<Self>) {
        self.test_form_open = false;
        self.test_editing = None;
        self.test_error = None;
        cx.notify();
    }

    fn submit_test(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if !self.test_form_open {
            return;
        }
        let name = self.input_value(InputKey::TestName, cx).trim().to_owned();
        let url = self.input_value(InputKey::TestUrl, cx).trim().to_owned();
        let icon = self.input_value(InputKey::TestIcon, cx).trim().to_owned();
        if name.is_empty() {
            self.test_error = Some(kit::tr("tests.modals.test.errors.nameRequired", "Enter a name"));
            cx.notify();
            return;
        }
        if url.is_empty() || !is_valid_http_url(&url) {
            self.test_error = Some(kit::tr("tests.modals.test.errors.urlRequired", "Enter a test URL"));
            cx.notify();
            return;
        }
        let mut list = self.draft.test_list.clone();
        match self.test_editing {
            Some(ix) => {
                let Some(item) = list.get_mut(ix) else {
                    self.close_test_form(cx);
                    return;
                };
                item.name = name;
                item.url = url;
                item.icon = icon;
                if item.uid.is_empty() {
                    item.uid = nanoid::nanoid!();
                }
            }
            None => list.push(TestItemModel {
                uid: nanoid::nanoid!(),
                name,
                url,
                icon,
            }),
        }
        self.close_test_form(cx);
        self.set_test_list(list, cx);
    }

    fn delete_test(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= self.draft.test_list.len() {
            return;
        }
        let mut list = self.draft.test_list.clone();
        list.remove(index);
        if self.test_editing.is_some() {
            self.close_test_form(cx);
        }
        self.set_test_list(list, cx);
    }

    fn move_test(&mut self, index: usize, up: bool, cx: &mut Context<Self>) {
        let target = if up { index.checked_sub(1) } else { Some(index + 1) };
        let Some(target) = target.filter(|t| *t < self.draft.test_list.len()) else {
            return;
        };
        let mut list = self.draft.test_list.clone();
        list.swap(index, target);
        if self.test_editing.is_some() {
            self.close_test_form(cx);
        }
        self.set_test_list(list, cx);
    }

    fn reset_tests(&mut self, cx: &mut Context<Self>) {
        self.close_test_form(cx);
        self.set_test_list(default_test_items(), cx);
    }

    fn set_test_list(&mut self, list: Vec<TestItemModel>, cx: &mut Context<Self>) {
        if list == self.draft.test_list && self.draft.has_custom_test_list {
            return;
        }
        let payload: Vec<IVergeTestItem> = list.iter().map(TestItemModel::to_verge_item).collect();
        self.draft.test_list = list;
        self.draft.has_custom_test_list = true;
        self.commit(
            "test_list",
            |dst, src| {
                dst.test_list = src.test_list.clone();
                dst.has_custom_test_list = src.has_custom_test_list;
            },
            IVerge {
                test_list: Some(payload),
                ..IVerge::default()
            },
            cx,
        );
    }

    fn select_state(&self, choice: Choice) -> Option<&SelectEntity> {
        self.selects.iter().find(|(c, _)| *c == choice).map(|(_, state)| state)
    }

    fn input(&self, key: InputKey) -> &Entity<InputState> {
        &self.inputs[&key]
    }
}

fn validate_web_ui_template(value: &str) -> Result<(), String> {
    if value.is_empty() {
        return Err(kit::tr("settings.modals.webUI.errors.empty", "Enter a URL"));
    }
    let probe = ClashInfo {
        server: "127.0.0.1:9097".to_owned(),
        secret: Some("secret".to_owned()),
        ..ClashInfo::default()
    };
    expand_web_ui_url(value, Some(&probe)).map(|_| ()).map_err(|_| {
        kit::tr(
            "settings.modals.webUI.messages.placeholderInstruction",
            "Replace host, port, secret with %host, %port, %secret",
        )
    })
}

/// Locate the newest custom tray icon of each kind, preferring `.ico` over `.png`.
fn load_icon_paths() -> TrayIconPaths {
    let Ok(dir) = dirs::app_home_dir().map(|home| home.join("icons")) else {
        return TrayIconPaths::default();
    };
    let mut paths = TrayIconPaths::default();
    for kind in [TrayIconKind::Common, TrayIconKind::SysProxy, TrayIconKind::Tun] {
        paths.set(kind, newest_icon(&dir, kind.as_str()));
    }
    paths
}

fn newest_icon(dir: &Path, name: &str) -> Option<String> {
    let entries = std::fs::read_dir(dir).ok()?;
    let mut best: Option<(u64, bool, PathBuf)> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(ext) = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase) else {
            continue;
        };
        if ext != "png" && ext != "ico" {
            continue;
        }
        let stamp = extract_icon_timestamp(&path.to_string_lossy(), name);
        let Ok(stamp) = stamp.parse::<u64>() else {
            continue;
        };
        let is_ico = ext == "ico";
        let better = best.as_ref().is_none_or(|(s, ico, _)| (stamp, is_ico) > (*s, *ico));
        if better {
            best = Some((stamp, is_ico, path));
        }
    }
    best.map(|(_, _, path)| path.to_string_lossy().into_owned())
}

impl Render for Preferences {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.needs_sync {
            cx.defer_in(window, |this, window, cx| this.sync_widgets(window, cx));
        }
        if let Some(key) = self.focus_next.take() {
            cx.defer_in(window, move |this, window, cx| this.focus_input(key, window, cx));
        }
        interaction::begin_rows(cx);
        let mut header = None;
        let mut footer = None;
        let body = match self.section {
            Section::Theme => {
                let layout = self.theme_section(window, cx);
                header = Some(layout.header);
                footer = layout.footer;
                layout.body
            }
            Section::Layout => self.render_layout(cx),
            Section::Misc => self.render_misc(cx),
            Section::Lite => self.lightweight_section(cx),
            Section::Hotkey => self.hotkey_section(cx),
            Section::WebUi => self.web_ui_section(cx),
        };
        interaction::claim_enter(div().id("preferences-root"))
            .track_focus(&self.hotkey_focus)
            .size_full()
            .flex()
            .flex_col()
            .gap(px(10.))
            .overflow_hidden()
            .text_size(px(14.))
            .text_color(cx.theme().foreground)
            .children(header.map(|header| header.flex_shrink_0().pl(px(4.)).pr(px(14.)).pt(px(2.))))
            .child({
                let area = div()
                    .id(("preference-dialog", self.section as usize))
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .on_scroll(self.wheel.listener(&self.scroll, cx))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .gap_4()
                            .pl(px(4.))
                            .pr(px(14.))
                            .when_some(self.load_error.clone(), |el, err| {
                                el.child(widgets::error_banner(err, cx))
                            })
                            .child(body),
                    );
                kit::scroll_frame(area, &self.scroll).w_full().flex_1().min_h_0()
            })
            .children(footer.map(|footer| footer.flex_shrink_0().pl(px(4.)).pr(px(14.)).pb(px(2.))))
    }
}

pub(super) struct TestSite {
    pub name: String,
    pub url: String,
    pub icon: String,
}

pub(super) fn test_sites(verge: &crate::config::IVerge) -> Vec<TestSite> {
    match &verge.test_list {
        Some(items) => items
            .iter()
            .filter_map(|item| {
                let url = item.url.as_deref()?;
                Some(TestSite {
                    name: item.name.as_deref().unwrap_or(url).to_owned(),
                    url: url.to_owned(),
                    icon: item.icon.as_deref().unwrap_or_default().to_owned(),
                })
            })
            .collect(),
        None => model::default_test_items()
            .into_iter()
            .map(|item| TestSite {
                name: item.name,
                url: item.url,
                icon: item.icon,
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_ui_template_validation_requires_http_url() {
        assert!(validate_web_ui_template("https://example.com/?port=%port&secret=%secret").is_ok());
        assert!(validate_web_ui_template("").is_err());
        assert!(validate_web_ui_template("ftp://example.com").is_err());
    }
}
