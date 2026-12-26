mod appearance;
mod edits;
mod fields;
mod general;
pub(super) mod interaction;
mod model;
mod theme;
mod widgets;

use std::{
    cell::Cell,
    collections::{BTreeMap, HashMap},
    path::Path,
    rc::Rc,
};

use gpui::{
    AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement, Keystroke, ParentElement as _,
    Render, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    ActiveTheme as _, IndexPath,
    input::{InputEvent, InputState},
    select::{SelectEvent, SelectState},
};
use tristr::alias::String as TriString;

use crate::{
    config::{ClashInfo, Config, IVerge, IVergeTestItem},
    feat,
    ui::{format, kit, locale::t, style},
    utils::dirs,
};

use self::{
    edits::{Edits, Settled},
    fields::{Choice, Field, TRAY_ICONS, Toggle, TrayIcon},
    model::{HotkeyError, SelectOption, WebUiUrlError},
    theme::{SchemeEditor, scheme},
};

type SelectEntity = Entity<SelectState<Vec<SelectOption>>>;

/// Newest custom tray icon on disk by [`TrayIcon::name`].
type IconPaths = HashMap<&'static str, String>;

/// Text inputs owned by the panes.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum InputKey {
    /// A single-value setting, saved on Enter and on blur.
    Setting(Field),
    /// An entry of [`model::THEME_FIELDS`].
    Theme(usize),
    SchemeFilter,
    SchemeName,
    SchemeHex,
    WebUi,
    TestName,
    TestUrl,
    TestIcon,
}

impl InputKey {
    fn all() -> impl Iterator<Item = Self> {
        fields::fields()
            .map(Self::Setting)
            .chain((0..model::THEME_FIELDS.len()).map(Self::Theme))
            .chain([
                Self::SchemeFilter,
                Self::SchemeName,
                Self::SchemeHex,
                Self::WebUi,
                Self::TestName,
                Self::TestUrl,
                Self::TestIcon,
            ])
    }

    const fn is_theme(self) -> bool {
        matches!(self, Self::Theme(_))
    }

    /// The stored text this input mirrors; `None` for forms that start empty.
    fn stored(self, verge: &IVerge) -> Option<String> {
        match self {
            Self::Setting(field) => Some(field.text(verge)),
            Self::Theme(index) => Some(model::theme_text(verge, index).to_owned()),
            _ => None,
        }
    }

    /// `dark` describes the scheme in use, whose colors an empty override keeps.
    fn placeholder(self, verge: &IVerge, dark: bool) -> SharedString {
        match self {
            Self::Setting(field) => field.placeholder().into(),
            Self::Theme(model::FONT) => style::DEFAULT_FONT.into(),
            Self::Theme(index) => scheme::override_default(model::theme_mode(verge), dark, index).into(),
            Self::SchemeFilter => t!("settings.components.verge.theme.messages.search"),
            Self::WebUi => "https://example.com/?hostname=%host&port=%port&secret=%secret".into(),
            Self::TestName => t!("shared.labels.name"),
            Self::TestUrl => "https://www.example.com".into(),
            Self::TestIcon => t!("tests.modals.test.fields.icon"),
            Self::SchemeName | Self::SchemeHex => SharedString::default(),
        }
    }
}

struct TextInput {
    state: Entity<InputState>,
    /// Edited and not saved yet, so reloads leave the text alone.
    dirty: bool,
    error: Option<SharedString>,
}

/// One slot per operation, so a second click waits for the first.
#[derive(Default)]
struct Jobs {
    load: kit::AsyncJob,
    script: kit::AsyncJob,
    icon: kit::AsyncJob,
    copy_env: kit::AsyncJob,
    lightweight: kit::AsyncJob,
    logs: kit::AsyncJob,
    web_ui: kit::AsyncJob,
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
            Self::Theme => t!("settings.components.verge.theme.title"),
            Self::Layout => t!("settings.components.verge.layout.title"),
            Self::Misc => t!("settings.modals.misc.title"),
            Self::Hotkey => t!("settings.modals.hotkey.title"),
            Self::WebUi => t!("settings.modals.webUI.title"),
            Self::Lite => t!("settings.modals.liteMode.title"),
        }
        .into()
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

/// The overview and preference dialogs share one draft of the Verge settings.
pub(crate) struct Preferences {
    section: Section,
    scroll: ScrollHandle,
    wheel: super::wheel::Wheel,
    loaded: bool,
    load_error: Option<SharedString>,
    edits: Edits,
    jobs: Jobs,

    selects: Vec<(Choice, SelectEntity)>,
    select_language: &'static str,
    inputs: HashMap<InputKey, TextInput>,
    needs_sync: bool,

    hotkey_focus: FocusHandle,
    recording: Option<&'static str>,
    /// Alive while recording, so shortcuts bound by the dialog or the app can be recorded too.
    recorder: Option<Subscription>,

    icon_paths: IconPaths,
    /// The tray icon a file is being picked for.
    icon_target: &'static str,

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
    web_ui_error: Option<SharedString>,

    test_editing: Option<usize>,
    test_form_open: bool,
    test_error: Option<SharedString>,

    _subscriptions: Vec<Subscription>,
}

impl Preferences {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut edits = Edits::default();
        edits.load(IVerge::template());
        let draft = edits.draft();
        let mut subscriptions = Vec::new();

        let mut selects = Vec::new();
        for choice in fields::choices() {
            let options = choice.options();
            let index = options
                .iter()
                .position(|option| option.value == choice.value(draft))
                .map(|ix| IndexPath::default().row(ix));
            let state = cx.new(|cx| SelectState::new(options, index, window, cx));
            subscriptions.push(cx.subscribe_in(
                &state,
                window,
                move |this, _, event: &SelectEvent<Vec<SelectOption>>, _window, cx| {
                    if let SelectEvent::Confirm(Some(value)) = event {
                        this.set_choice(choice, value, cx);
                    }
                },
            ));
            selects.push((choice, state));
        }

        let mut inputs = HashMap::new();
        for key in InputKey::all() {
            let initial = key.stored(draft).unwrap_or_default();
            let placeholder = key.placeholder(draft, cx.theme().is_dark());
            let state = cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(initial)
                    .placeholder(placeholder)
            });
            subscriptions.push(
                cx.subscribe_in(&state, window, move |this, _, event: &InputEvent, window, cx| {
                    this.on_input_event(key, event, window, cx);
                }),
            );
            let input = TextInput {
                state,
                dirty: false,
                error: None,
            };
            inputs.insert(key, input);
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
            select_language: fields::LANGUAGE.value(draft),
            edits,
            jobs: Jobs::default(),
            selects,
            inputs,
            needs_sync: false,
            hotkey_focus: cx.focus_handle(),
            recording: None,
            recorder: None,
            icon_paths: IconPaths::new(),
            icon_target: "",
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
            _subscriptions: subscriptions,
        }
    }

    /// Reload the persisted config. Changes being written and unsaved input survive.
    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        let finished = self.edits.finished();
        self.jobs.load.start(
            cx,
            async {
                let verge = Config::verge().await.latest_arc();
                let icons = tokio::task::spawn_blocking(load_icon_paths).await.unwrap_or_default();
                Ok((verge, icons))
            },
            move |this, result, cx| {
                if finished != this.edits.finished() {
                    this.refresh(cx);
                    return;
                }
                match result {
                    Ok((verge, icons)) => {
                        this.edits.load(IVerge::clone(&verge));
                        this.icon_paths = icons;
                        this.loaded = true;
                        this.load_error = None;
                        this.needs_sync = true;
                    }
                    Err(err) => this.load_error = Some(err.to_string().into()),
                }
            },
        );
    }

    pub(super) fn select_section(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        self.section = section;
        self.stop_recording();
        self.show_top();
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

    fn show_top(&self) {
        self.scroll.set_offset(gpui::point(px(0.), px(0.)));
    }

    const fn draft(&self) -> &IVerge {
        self.edits.draft()
    }

    fn is_pending(&self, key: &str) -> bool {
        self.edits.is_pending(key)
    }

    /// Show a change at once and persist it, or take it back when that fails.
    fn commit(&mut self, key: &'static str, patch: IVerge, cx: &mut Context<Self>) {
        self.commit_then(key, patch, |_, _, _| {}, cx);
    }

    /// `commit`, then hand the failure message, if any, to `done`.
    fn commit_then(
        &mut self,
        key: &'static str,
        patch: IVerge,
        done: impl FnOnce(&mut Self, Option<String>, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let id = self.edits.begin(key, patch.clone());
        kit::run(
            cx,
            async move { Ok(feat::patch_verge_config(patch).await?) },
            move |this, result, cx| {
                if this.edits.settle(id, result.is_ok()) == Settled::Superseded {
                    return;
                }
                let error = result.err().map(|err| err.to_string());
                if let Some(message) = &error {
                    this.needs_sync = true;
                    kit::error(message);
                }
                done(this, error, cx);
            },
        );
        cx.notify();
    }

    fn set_toggle(&mut self, toggle: Toggle, value: bool, cx: &mut Context<Self>) {
        if toggle.value(self.draft()) != value {
            self.commit(toggle.key, (toggle.patch)(value), cx);
        }
    }

    fn set_choice(&mut self, choice: Choice, value: &str, cx: &mut Context<Self>) {
        if choice.value(self.draft()) != value && choice.option(value).is_some() {
            self.commit(choice.key, (choice.patch)(value), cx);
        }
    }

    // MARK: Text inputs

    fn input(&self, key: InputKey) -> &Entity<InputState> {
        &self.inputs[&key].state
    }

    fn input_value(&self, key: InputKey, cx: &gpui::App) -> String {
        self.input(key).read(cx).value().to_string()
    }

    fn set_input(&self, key: InputKey, value: impl Into<SharedString>, window: &mut Window, cx: &mut Context<Self>) {
        self.input(key)
            .update(cx, |input, cx| input.set_value(value.into(), window, cx));
    }

    fn focus_input(&self, key: InputKey, window: &mut Window, cx: &mut Context<Self>) {
        self.input(key).update(cx, |input, cx| input.focus(window, cx));
    }

    /// The input shows what is stored again, or its text was saved.
    fn mark_clean(&mut self, matches: impl Fn(InputKey) -> bool) {
        for (_, input) in self.inputs.iter_mut().filter(|(key, _)| matches(**key)) {
            input.dirty = false;
            input.error = None;
        }
    }

    fn on_input_event(&mut self, key: InputKey, event: &InputEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            InputEvent::Change => {
                let raw = self.input_value(key, cx);
                let stored = key.stored(self.draft());
                if let Some(input) = self.inputs.get_mut(&key) {
                    input.dirty = stored.is_some_and(|stored| stored.trim() != raw.trim());
                    input.error = None;
                }
                match key {
                    InputKey::Theme(_) => self.theme_error = None,
                    InputKey::WebUi => self.web_ui_error = None,
                    InputKey::TestName | InputKey::TestUrl | InputKey::TestIcon => self.test_error = None,
                    InputKey::SchemeName | InputKey::SchemeHex => self.on_scheme_input(key, &raw),
                    InputKey::SchemeFilter => self.show_top(),
                    InputKey::Setting(_) => {}
                }
                cx.notify();
            }
            InputEvent::PressEnter { .. } => match key {
                InputKey::WebUi => self.submit_web_ui(window, cx),
                InputKey::TestName | InputKey::TestUrl | InputKey::TestIcon => self.submit_test(cx),
                InputKey::SchemeName | InputKey::SchemeHex => self.save_scheme(cx),
                InputKey::SchemeFilter => self.pick_scheme(cx),
                InputKey::Theme(_) => self.save_theme(cx),
                InputKey::Setting(field) => self.commit_input(field, window, cx),
            },
            InputEvent::Blur => {
                if let InputKey::Setting(field) = key {
                    self.commit_input(field, window, cx);
                }
            }
            InputEvent::Focus => {}
        }
    }

    /// Validate and persist a single-value text input.
    fn commit_input(&mut self, field: Field, window: &mut Window, cx: &mut Context<Self>) {
        let key = InputKey::Setting(field);
        if !self.inputs[&key].dirty {
            return;
        }
        match field.parse(&self.input_value(key, cx), self.draft()) {
            Ok(patch) => {
                self.mark_clean(|other| other == key);
                if let Some(patch) = patch {
                    self.commit(field.key, patch, cx);
                }
                self.set_input(key, field.text(self.draft()), window, cx);
            }
            Err(message) => {
                if let Some(input) = self.inputs.get_mut(&key) {
                    input.error = Some(message);
                }
            }
        }
        cx.notify();
    }

    /// Push draft values into widgets that are not being edited.
    fn sync_widgets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.needs_sync) {
            return;
        }
        let language = fields::LANGUAGE.value(self.edits.saved());
        let relabel = std::mem::replace(&mut self.select_language, language) != language;
        for (choice, state) in &self.selects {
            let value = choice.value(self.draft()).to_owned();
            let options = relabel.then(|| choice.options());
            state.update(cx, |select, cx| {
                if let Some(options) = options {
                    select.set_items(options, window, cx);
                }
                select.set_selected_value(&value, window, cx);
            });
        }
        let dark = cx.theme().is_dark();
        for (key, input) in &self.inputs {
            let placeholder =
                (key.is_theme() || *key == InputKey::SchemeFilter).then(|| key.placeholder(self.draft(), dark));
            let value = key.stored(self.draft()).filter(|_| !input.dirty);
            input.state.update(cx, |state, cx| {
                if let Some(placeholder) = placeholder {
                    state.set_placeholder(placeholder, window, cx);
                }
                if let Some(value) = value
                    && state.value().as_ref() != value
                {
                    state.set_value(value, window, cx);
                }
            });
        }
        cx.notify();
    }

    /// Run a button's work unless its last click is still busy.
    fn run_action(
        job: &kit::AsyncJob,
        work: impl Future<Output = anyhow::Result<()>> + Send + 'static,
        success: Option<SharedString>,
        cx: &mut Context<Self>,
    ) {
        if !job.busy() {
            job.run(cx, work, move |_, (), _| {
                if let Some(message) = success {
                    kit::notice(message);
                }
            });
        }
    }

    // MARK: Startup script

    fn browse_startup_script(&self, cx: &mut Context<Self>) {
        if self.jobs.script.busy() {
            return;
        }
        self.jobs.script.run(
            cx,
            async {
                let dialog = rfd::AsyncFileDialog::new().add_filter("Shell Script", &["sh", "bat", "ps1"]);
                Ok(dialog
                    .pick_file()
                    .await
                    .map(|file| file.path().to_string_lossy().into_owned()))
            },
            |this, picked, cx| {
                if let Some(path) = picked {
                    this.set_startup_script(&path, cx);
                }
            },
        );
    }

    fn startup_script(&self) -> &str {
        self.draft().startup_script.as_deref().unwrap_or_default()
    }

    fn set_startup_script(&mut self, path: &str, cx: &mut Context<Self>) {
        if self.startup_script() != path {
            let patch = IVerge {
                startup_script: Some(path.into()),
                ..IVerge::default()
            };
            self.commit("startup_script", patch, cx);
        }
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
            _ => match model::keystroke_to_hotkey(keystroke) {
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
        let (mut map, extras) = model::parse_hotkeys_list(self.draft().hotkeys.as_deref());
        let previous = if combo.is_empty() {
            map.remove(func)
        } else {
            map.insert(func, combo)
        };
        if previous.as_ref() == map.get(func) {
            return;
        }
        match model::validate_hotkeys(&map) {
            Ok(()) => self.save_hotkeys(&map, &extras, cx),
            Err(HotkeyError::Invalid(combo)) => {
                kit::error(format!("{}: {combo}", t!("settings.modals.hotkey.errors.invalid")));
            }
            Err(HotkeyError::Duplicate(combo)) => {
                kit::error(format!("{}: {combo}", t!("settings.modals.hotkey.errors.duplicate")));
            }
        }
    }

    fn clear_all_hotkeys(&mut self, cx: &mut Context<Self>) {
        let (map, extras) = model::parse_hotkeys_list(self.draft().hotkeys.as_deref());
        if !map.is_empty() {
            self.save_hotkeys(&BTreeMap::new(), &extras, cx);
        }
    }

    fn save_hotkeys(&mut self, map: &BTreeMap<&'static str, String>, extras: &[String], cx: &mut Context<Self>) {
        let patch = IVerge {
            hotkeys: Some(model::serialize_hotkeys_list(map, extras)),
            ..IVerge::default()
        };
        self.commit("hotkeys", patch, cx);
    }

    // MARK: Navigation order and home cards

    fn menu_order(&self) -> Vec<&'static str> {
        model::menu_order(self.draft().menu_order.as_deref())
    }

    fn move_menu_item(&mut self, index: usize, up: bool, cx: &mut Context<Self>) {
        let mut order = self.menu_order();
        if let Some(target) = model::neighbour(index, up, order.len()) {
            order.swap(index, target);
            self.set_menu_order(&order, cx);
        }
    }

    fn set_menu_order(&mut self, order: &[&str], cx: &mut Context<Self>) {
        let patch = IVerge {
            menu_order: Some(order.iter().map(|&path| path.into()).collect()),
            ..IVerge::default()
        };
        self.commit("menu_order", patch, cx);
    }

    fn set_home_card(&mut self, card: &'static str, visible: bool, cx: &mut Context<Self>) {
        let patch = IVerge {
            home_cards: Some(model::with_home_card(self.draft(), card, visible)),
            ..IVerge::default()
        };
        self.commit("home_cards", patch, cx);
    }

    // MARK: Tray icons

    fn browse_tray_icon(&mut self, icon: TrayIcon, cx: &mut Context<Self>) {
        if self.jobs.icon.busy() {
            return;
        }
        let name = icon.name;
        self.icon_target = name;
        let previous = self
            .icon_paths
            .get(name)
            .map_or_default(|path| model::extract_icon_timestamp(path, name));
        self.jobs.icon.run(
            cx,
            async move {
                let dialog = rfd::AsyncFileDialog::new().add_filter("Tray Icon Image", &["png", "ico"]);
                let Some(file) = dialog.pick_file().await else {
                    return Ok(None);
                };
                let info = feat::IconInfo {
                    name: name.into(),
                    previous_t: previous.into(),
                    current_t: chrono::Utc::now().timestamp_millis().to_string().into(),
                };
                let copied = feat::copy_icon_file(file.path(), &info).await?;
                Ok(Some(copied.to_string_lossy().into_owned()))
            },
            move |this, picked, cx| {
                if let Some(path) = picked {
                    this.icon_paths.insert(name, path);
                    this.set_toggle(icon.custom, true, cx);
                }
            },
        );
    }

    // MARK: Web dashboards

    fn submit_web_ui(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let value = self.input_value(InputKey::WebUi, cx).trim().to_owned();
        let mut list = model::web_uis(self.draft());
        let editing = self.web_ui_editing.filter(|ix| *ix < list.len());
        let duplicate = || {
            list.iter()
                .enumerate()
                .any(|(ix, url)| *url == value && Some(ix) != editing)
                .then(|| t!("settings.modals.webUI.errors.duplicate"))
        };
        self.web_ui_error = web_ui_template_error(&value).or_else(duplicate);
        if self.web_ui_error.is_some() {
            cx.notify();
            return;
        }
        match editing {
            Some(ix) => list[ix] = value.into(),
            None => list.push(value.into()),
        }
        self.edit_web_ui(None, window, cx);
        self.set_web_uis(list, cx);
    }

    /// Put an entry into the form, or leave the form empty for a new one.
    fn edit_web_ui(&mut self, index: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let value = index.and_then(|ix| model::web_uis(self.draft()).into_iter().nth(ix));
        self.web_ui_editing = index.filter(|_| value.is_some());
        self.web_ui_error = None;
        self.set_input(InputKey::WebUi, value.unwrap_or_default().to_string(), window, cx);
        if self.web_ui_editing.is_some() {
            self.focus_input(InputKey::WebUi, window, cx);
        }
        cx.notify();
    }

    fn delete_web_ui(&mut self, index: usize, cx: &mut Context<Self>) {
        let mut list = model::web_uis(self.draft());
        if index >= list.len() {
            return;
        }
        list.remove(index);
        self.web_ui_editing = self
            .web_ui_editing
            .filter(|ix| *ix != index)
            .map(|ix| ix - usize::from(ix > index));
        self.set_web_uis(list, cx);
    }

    fn reset_web_uis(&mut self, cx: &mut Context<Self>) {
        self.web_ui_editing = None;
        self.set_web_uis(model::default_web_uis(), cx);
    }

    fn set_web_uis(&mut self, list: Vec<TriString>, cx: &mut Context<Self>) {
        if list != model::web_uis(self.draft()) {
            let patch = IVerge {
                web_ui_list: Some(list),
                ..IVerge::default()
            };
            self.commit("web_ui_list", patch, cx);
        }
        cx.notify();
    }

    fn open_web_ui(&self, index: usize, cx: &mut Context<Self>) {
        let Some(template) = model::web_uis(self.draft()).into_iter().nth(index) else {
            return;
        };
        if self.jobs.web_ui.busy() {
            return;
        }
        self.jobs.web_ui.start(
            cx,
            async move {
                let info = Config::clash().await.data_arc().get_client_info();
                match model::expand_web_ui_url(&template, Some(&info)) {
                    Ok(url) => {
                        open::that(url)?;
                        Ok(None)
                    }
                    Err(err) => Ok(Some(err)),
                }
            },
            |_, result, _| {
                // Translations live on the UI thread, so map errors here rather than in the task.
                let failed = t!("settings.modals.webUI.errors.openFailed");
                match result {
                    Ok(None) => {}
                    Ok(Some(WebUiUrlError::ClashInfoUnavailable)) => {
                        kit::error(t!("settings.modals.webUI.errors.clashInfoUnavailable"));
                    }
                    Ok(Some(WebUiUrlError::InvalidServer(server))) => kit::error(format::template(
                        &t!("settings.modals.webUI.errors.invalidServer"),
                        &[("{{server}}", &server)],
                    )),
                    Ok(Some(WebUiUrlError::Empty | WebUiUrlError::InvalidUrl)) => kit::error(failed),
                    Err(err) => kit::error(format!("{failed}: {err}")),
                }
            },
        );
    }

    // MARK: Website test list

    fn open_test_form(&mut self, index: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let item = match index {
            Some(ix) => match model::tests(self.draft()).get(ix) {
                Some(item) => item.clone(),
                None => return,
            },
            None => IVergeTestItem::default(),
        };
        for (key, text) in [
            (InputKey::TestName, item.name),
            (InputKey::TestUrl, item.url),
            (InputKey::TestIcon, item.icon),
        ] {
            self.set_input(key, text.unwrap_or_default().to_string(), window, cx);
        }
        self.test_editing = index;
        self.test_form_open = true;
        self.test_error = None;
        self.focus_input(InputKey::TestName, window, cx);
        cx.notify();
    }

    fn close_test_form(&mut self, cx: &mut Context<Self>) {
        self.test_form_open = false;
        self.test_editing = None;
        self.test_error = None;
        cx.notify();
    }

    fn submit_test(&mut self, cx: &mut Context<Self>) {
        if !self.test_form_open {
            return;
        }
        let [name, url, icon] =
            [InputKey::TestName, InputKey::TestUrl, InputKey::TestIcon].map(|key| self.input_value(key, cx));
        let (name, url) = (model::non_empty(&name), model::non_empty(&url));
        self.test_error = if name.is_none() {
            Some(t!("tests.modals.test.errors.nameRequired"))
        } else if !url.as_deref().is_some_and(model::is_valid_http_url) {
            Some(t!("tests.modals.test.errors.urlRequired"))
        } else {
            None
        };
        if self.test_error.is_some() {
            cx.notify();
            return;
        }
        let mut list = model::tests(self.draft()).to_vec();
        let mut item = IVergeTestItem {
            uid: Some(nanoid::nanoid!().into()),
            name,
            url,
            icon: model::non_empty(&icon),
        };
        match self.test_editing.map(|ix| list.get_mut(ix)) {
            Some(Some(edited)) => {
                if edited.uid.as_ref().is_some_and(|uid| !uid.is_empty()) {
                    item.uid.clone_from(&edited.uid);
                }
                *edited = item;
            }
            Some(None) => return self.close_test_form(cx),
            None => list.push(item),
        }
        self.close_test_form(cx);
        self.set_tests(list, cx);
    }

    fn delete_test(&mut self, index: usize, cx: &mut Context<Self>) {
        let mut list = model::tests(self.draft()).to_vec();
        if index < list.len() {
            list.remove(index);
            self.set_tests(list, cx);
        }
    }

    fn move_test(&mut self, index: usize, up: bool, cx: &mut Context<Self>) {
        let mut list = model::tests(self.draft()).to_vec();
        if let Some(target) = model::neighbour(index, up, list.len()) {
            list.swap(index, target);
            self.set_tests(list, cx);
        }
    }

    fn reset_tests(&mut self, cx: &mut Context<Self>) {
        self.close_test_form(cx);
        self.set_tests(model::default_tests(), cx);
    }

    /// The form edits an entry by its place in the list, so a changed list closes it.
    fn set_tests(&mut self, list: Vec<IVergeTestItem>, cx: &mut Context<Self>) {
        if self.test_editing.is_some() {
            self.close_test_form(cx);
        }
        let patch = IVerge {
            test_list: Some(list),
            ..IVerge::default()
        };
        self.commit("test_list", patch, cx);
    }
}

fn web_ui_template_error(value: &str) -> Option<SharedString> {
    if value.is_empty() {
        return Some(t!("settings.modals.webUI.errors.empty"));
    }
    let probe = ClashInfo {
        server: "127.0.0.1:9097".to_owned(),
        secret: Some("secret".to_owned()),
        ..ClashInfo::default()
    };
    model::expand_web_ui_url(value, Some(&probe))
        .is_err()
        .then(|| t!("settings.modals.webUI.messages.placeholderInstruction"))
}

fn load_icon_paths() -> IconPaths {
    let Ok(dir) = dirs::app_home_dir().map(|home| home.join("icons")) else {
        return IconPaths::new();
    };
    TRAY_ICONS
        .into_iter()
        .filter_map(|icon| Some((icon.name, newest_icon(&dir, icon.name)?)))
        .collect()
}

/// Locate the newest custom icon called `name`, preferring `.ico` over `.png`.
fn newest_icon(dir: &Path, name: &str) -> Option<String> {
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let extension = path.extension()?.to_str()?.to_ascii_lowercase();
            let path = path.to_string_lossy().into_owned();
            let stamp = model::extract_icon_timestamp(&path, name).parse::<u64>().ok()?;
            matches!(extension.as_str(), "png" | "ico").then_some((stamp, extension == "ico", path))
        })
        .max()
        .map(|(_, _, path)| path)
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
                                el.child(kit::banner(kit::Tone::Error, None, err, None, cx))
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

pub(super) fn test_sites(verge: &IVerge) -> Vec<TestSite> {
    model::tests(verge)
        .iter()
        .filter_map(|item| {
            let url = item.url.as_deref()?;
            Some(TestSite {
                name: item.name.as_deref().unwrap_or(url).to_owned(),
                url: url.to_owned(),
                icon: item.icon.as_deref().unwrap_or_default().to_owned(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_ui_template_validation_requires_http_url() {
        assert!(web_ui_template_error("https://example.com/?port=%port&secret=%secret").is_none());
        assert!(web_ui_template_error("").is_some());
        assert!(web_ui_template_error("ftp://example.com").is_some());
    }
}
