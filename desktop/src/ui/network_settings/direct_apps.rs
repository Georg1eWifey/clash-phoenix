//! Programs that never use the proxy. Every change applies at once.

use std::{collections::HashMap, path::Path, sync::Arc};

use gpui::{Context, Div, IntoElement as _, ParentElement as _, Styled as _, Window, div, px};
use gpui_component::{ActiveTheme as _, Disableable as _, Sizable as _, input::Input, spinner::Spinner};

use crate::config::IVerge;
use crate::feat::{ProcessLookup, RunningApp, list_running_apps, program_name};
use crate::ui::kit::{self, tr};

use super::fields::{self, Field, Queue};
use super::widgets::{
    Tone, banner, card_title, ghost_button, primary_button, segmented_frame, segmented_item, status_pill,
};
use super::{NetworkSettings, Snapshot};

pub(super) struct State {
    apps: Vec<String>,
    saving: bool,
    picking: bool,
    error: Option<String>,
    name: Field,
    search: Field,
    /// Full paths seen since launch, by lowercase program name, to offer one exact file.
    paths: HashMap<String, String>,
    running: Option<Running>,
    /// Bumped per listing, so a late reply cannot replace a newer one.
    generation: u64,
}

/// The open list of running programs.
struct Running {
    lookup: Arc<ProcessLookup>,
    apps: Vec<RunningApp>,
    loading: bool,
    error: Option<String>,
}

impl State {
    pub(super) fn new(queue: &Queue, window: &mut Window, cx: &mut Context<NetworkSettings>) -> Self {
        Self {
            apps: Vec::new(),
            saving: false,
            picking: false,
            error: None,
            name: fields::input(queue, "game.exe", window, cx),
            search: fields::filter(queue, &tr("settings.modals.directApps.search", "Search"), window, cx),
            paths: HashMap::new(),
            running: None,
            generation: 0,
        }
    }

    pub(super) fn apply(&mut self, snap: &Snapshot) {
        // While saving, the list already shows what was asked for.
        if !self.saving {
            self.apps = snap
                .verge
                .direct_apps
                .iter()
                .flatten()
                .map(ToString::to_string)
                .collect();
        }
    }

    pub(super) fn close(&mut self) {
        self.running = None;
        self.error = None;
        self.generation = self.generation.wrapping_add(1);
    }
}

fn is_path(entry: &str) -> bool {
    entry.contains(['/', '\\'])
}

/// The core ignores case when it matches a program.
fn same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

fn listed(apps: &[String], entry: &str) -> bool {
    apps.iter().any(|app| same(app, entry))
}

fn added(apps: &[String], entry: &str) -> Vec<String> {
    let mut next = apps.to_vec();
    if !listed(apps, entry) {
        next.push(entry.to_owned());
    }
    next
}

/// Swap the entry at `index`, dropping it instead when `entry` is already listed elsewhere.
fn replaced(apps: &[String], index: usize, entry: &str) -> Vec<String> {
    let mut next = apps.to_vec();
    if apps
        .iter()
        .enumerate()
        .any(|(other, app)| other != index && same(app, entry))
    {
        next.remove(index);
    } else if let Some(slot) = next.get_mut(index) {
        *slot = entry.to_owned();
    }
    next
}

/// What the text field asks to add: a program name or a full path.
fn typed_entry(text: &str) -> Result<&str, String> {
    // Copying a path from the file manager wraps it in quotes.
    let entry = text.trim().trim_matches('"').trim();
    let usable = phoenix_config_render::direct_app_rule(entry).is_some();
    if usable && (!is_path(entry) || Path::new(entry).is_absolute()) {
        Ok(entry)
    } else {
        Err(tr(
            "settings.modals.directApps.messages.invalid",
            "Enter a file name or a full path, without commas",
        ))
    }
}

/// A name with its path underneath, both cut off rather than pushing the controls away.
fn label(name: String, path: Option<String>, cx: &gpui::App) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w(px(160.))
        .child(div().truncate().text_size(px(13.)).child(kit::name(name)))
        .children(path.map(|path| kit::muted(path, cx).truncate()))
}

impl NetworkSettings {
    pub(super) fn render_direct_apps(&self, cx: &Context<Self>) -> Div {
        let state = &self.direct_apps;
        let busy = state.saving || state.picking;
        let mut list = kit::card(cx).child(card_title(
            tr("settings.modals.directApps.listTitle", "Always connect directly"),
            Some(
                tr(
                    "settings.modals.directApps.description",
                    "With TUN on, traffic from these apps still passes through the virtual adapter, but is never sent to a proxy.",
                )
                .into(),
            ),
            state.saving.then(|| {
                kit::row()
                    .child(Spinner::new().small())
                    .child(kit::muted(tr("settings.modals.directApps.applying", "Applying..."), cx))
                    .into_any_element()
            }),
            cx,
        ));
        if self.snap.clash.get_mode().as_deref() == Some("global") {
            list = list.child(banner(
                Tone::Warning,
                None,
                tr(
                    "settings.modals.directApps.globalMode",
                    "Rules are not used in Global mode, so this list has no effect until you leave it.",
                ),
                None,
                cx,
            ));
        }
        if let Some(error) = &state.error {
            list = list.child(banner(Tone::Danger, None, error.clone(), None, cx));
        }
        if state.apps.is_empty() {
            list = list.child(kit::muted(tr("settings.modals.directApps.empty", "No apps added."), cx));
        }
        list = list.children(
            state
                .apps
                .iter()
                .enumerate()
                .map(|(index, entry)| self.direct_app_row(index, entry, busy, cx)),
        );
        kit::column().child(list).child(self.add_direct_app_card(busy, cx))
    }

    fn direct_app_row(&self, index: usize, entry: &str, busy: bool, cx: &Context<Self>) -> Div {
        let one_file = is_path(entry);
        let name = program_name(entry).to_owned();
        let path = if one_file {
            Some(entry.to_owned())
        } else {
            self.direct_apps.paths.get(&entry.to_lowercase()).cloned()
        };
        let choices = path.map(|path| {
            let any = name.clone();
            segmented_frame(cx)
                .child(
                    segmented_item(
                        ("direct-app-any", index),
                        tr("settings.modals.directApps.anyCopy", "Any copy"),
                        !one_file,
                        busy,
                    )
                    .on_click(cx.listener({
                        let path = path.clone();
                        move |this, _, _, cx| {
                            if one_file {
                                this.direct_apps.paths.insert(any.to_lowercase(), path.clone());
                                this.save_direct_apps(replaced(&this.direct_apps.apps, index, &any), cx);
                            }
                        }
                    })),
                )
                .child(
                    segmented_item(
                        ("direct-app-file", index),
                        tr("settings.modals.directApps.thisFile", "This exact file"),
                        one_file,
                        busy || phoenix_config_render::direct_app_rule(&path).is_none(),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !one_file {
                            this.save_direct_apps(replaced(&this.direct_apps.apps, index, &path), cx);
                        }
                    })),
                )
        });
        kit::row()
            .flex_wrap()
            .justify_end()
            .child(label(name, one_file.then(|| entry.to_owned()), cx))
            .children(choices)
            .child(
                ghost_button(("direct-app-remove", index), tr("shared.actions.delete", "Delete"))
                    .disabled(busy)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let mut next = this.direct_apps.apps.clone();
                        if index < next.len() {
                            next.remove(index);
                            this.save_direct_apps(next, cx);
                        }
                    })),
            )
    }

    fn add_direct_app_card(&self, busy: bool, cx: &Context<Self>) -> Div {
        let state = &self.direct_apps;
        let running_label = if state.running.is_some() {
            tr("settings.modals.directApps.hideRunning", "Hide running apps")
        } else {
            tr("settings.modals.directApps.fromRunning", "Add from running apps")
        };
        let card = kit::card(cx)
            .child(card_title(
                tr("settings.modals.directApps.addTitle", "Add an app"),
                None,
                None,
                cx,
            ))
            .child(
                kit::row()
                    .flex_wrap()
                    .child(
                        primary_button("direct-apps-running", running_label)
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_running_apps(cx))),
                    )
                    .child(
                        ghost_button(
                            "direct-apps-browse",
                            tr("settings.modals.directApps.browse", "Browse..."),
                        )
                        .loading(state.picking)
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, _, cx| this.browse_direct_app(cx))),
                    ),
            )
            .child(
                kit::row()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&state.name.input).small().disabled(busy)),
                    )
                    .child(
                        ghost_button("direct-apps-add", tr("settings.modals.directApps.add", "Add"))
                            .disabled(busy)
                            .on_click(cx.listener(|this, _, _, cx| this.add_typed_app(cx))),
                    ),
            );
        match &state.running {
            Some(running) => card.child(self.running_apps(running, busy, cx)),
            None => card,
        }
    }

    fn running_apps(&self, running: &Running, busy: bool, cx: &Context<Self>) -> Div {
        let state = &self.direct_apps;
        let query = state.search.trimmed(cx).to_lowercase();
        let rows: Vec<Div> = running
            .apps
            .iter()
            .enumerate()
            .filter(|(_, app)| {
                app.name.to_lowercase().contains(&query)
                    || app
                        .path
                        .as_ref()
                        .is_some_and(|path| path.to_lowercase().contains(&query))
            })
            .map(|(index, app)| {
                let added =
                    listed(&state.apps, &app.name) || app.path.as_ref().is_some_and(|path| listed(&state.apps, path));
                let row = kit::row().child(label(app.name.clone(), app.path.clone(), cx));
                if added {
                    return row.child(status_pill(
                        tr("settings.modals.directApps.added", "Added"),
                        Tone::Success,
                        cx,
                    ));
                }
                let (name, path) = (app.name.clone(), app.path.clone());
                row.child(
                    ghost_button(("direct-app-pick", index), tr("settings.modals.directApps.add", "Add"))
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.add_program(&name, path.as_deref(), cx);
                        })),
                )
            })
            .collect();
        let mut section = kit::column()
            .gap_2()
            .pt_2()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(kit::muted(
                tr(
                    "settings.modals.directApps.runningHint",
                    "Apps show up when they connect while this list is open. Use yours for a moment, then refresh.",
                ),
                cx,
            ))
            .child(
                kit::row()
                    .child(div().flex_1().min_w_0().child(Input::new(&state.search.input).small()))
                    .child(
                        ghost_button("direct-apps-refresh", tr("shared.actions.refresh", "Refresh"))
                            .loading(running.loading)
                            .disabled(running.loading)
                            .on_click(cx.listener(|this, _, _, cx| this.load_running_apps(cx))),
                    ),
            );
        if let Some(error) = &running.error {
            section = section.child(banner(Tone::Danger, None, error.clone(), None, cx));
        } else if rows.is_empty() {
            let text = if running.loading {
                tr("shared.statuses.loading", "Loading...")
            } else {
                tr("shared.statuses.empty", "Empty")
            };
            section = section.child(kit::muted(text, cx));
        }
        section.children(rows)
    }

    fn toggle_running_apps(&mut self, cx: &mut Context<Self>) {
        if self.direct_apps.running.is_some() {
            self.direct_apps.close();
            cx.notify();
            return;
        }
        self.direct_apps.running = Some(Running {
            lookup: Arc::default(),
            apps: Vec::new(),
            loading: false,
            error: None,
        });
        self.load_running_apps(cx);
    }

    fn load_running_apps(&mut self, cx: &mut Context<Self>) {
        let state = &mut self.direct_apps;
        let Some(running) = &mut state.running else {
            return;
        };
        running.loading = true;
        state.generation = state.generation.wrapping_add(1);
        let generation = state.generation;
        kit::run(
            cx,
            list_running_apps(Arc::clone(&running.lookup)),
            move |this, result, _| {
                let state = &mut this.direct_apps;
                if generation != state.generation {
                    return;
                }
                let Some(running) = &mut state.running else {
                    return;
                };
                running.loading = false;
                match result {
                    Ok(apps) => {
                        for app in &apps {
                            if let Some(path) = &app.path {
                                state
                                    .paths
                                    .entry(app.name.to_lowercase())
                                    .or_insert_with(|| path.clone());
                            }
                        }
                        running.apps = apps;
                        running.error = None;
                    }
                    Err(err) => running.error = Some(err.to_string()),
                }
            },
        );
        cx.notify();
    }

    /// Add a program by name, remembering where it is so the entry can be narrowed to that file.
    fn add_program(&mut self, name: &str, path: Option<&str>, cx: &mut Context<Self>) {
        if phoenix_config_render::direct_app_rule(name).is_none() {
            kit::error(tr(
                "settings.modals.directApps.messages.invalid",
                "Enter a file name or a full path, without commas",
            ));
            return;
        }
        if let Some(path) = path {
            self.direct_apps.paths.insert(name.to_lowercase(), path.to_owned());
        }
        self.save_direct_apps(added(&self.direct_apps.apps, name), cx);
        cx.notify();
    }

    pub(super) fn add_typed_app(&mut self, cx: &mut Context<Self>) {
        let text = self.direct_apps.name.trimmed(cx);
        if text.is_empty() || self.direct_apps.saving || self.direct_apps.picking {
            return;
        }
        match typed_entry(&text) {
            Ok(entry) => {
                let next = added(&self.direct_apps.apps, entry);
                self.direct_apps.name.set("", cx);
                self.save_direct_apps(next, cx);
            }
            Err(error) => kit::error(error),
        }
        cx.notify();
    }

    fn browse_direct_app(&mut self, cx: &mut Context<Self>) {
        if self.direct_apps.picking {
            return;
        }
        self.direct_apps.picking = true;
        kit::run(
            cx,
            async move {
                let dialog = rfd::AsyncFileDialog::new();
                #[cfg(windows)]
                let dialog = dialog.add_filter("Programs", &["exe"]);
                Ok(dialog
                    .pick_file()
                    .await
                    .map(|file| file.path().to_string_lossy().into_owned()))
            },
            |this, result, cx| {
                this.direct_apps.picking = false;
                match result {
                    Ok(Some(path)) => this.add_program(program_name(&path), Some(&path), cx),
                    Ok(None) => {}
                    Err(err) => kit::error(err),
                }
            },
        );
        cx.notify();
    }

    fn save_direct_apps(&mut self, next: Vec<String>, cx: &mut Context<Self>) {
        let state = &mut self.direct_apps;
        if state.saving || next == state.apps {
            return;
        }
        let patch = IVerge {
            direct_apps: Some(next.iter().map(|app| app.as_str().into()).collect()),
            ..IVerge::default()
        };
        let previous = std::mem::replace(&mut state.apps, next);
        state.saving = true;
        state.error = None;
        kit::run(
            cx,
            async move {
                crate::cmd::patch_verge_config(patch).await?;
                Ok(())
            },
            |this, result, cx| {
                this.direct_apps.saving = false;
                if let Err(err) = result {
                    let text = format!(
                        "{}: {err}",
                        tr("shared.feedback.notifications.common.saveFailed", "Failed to save")
                    );
                    kit::error(&text);
                    this.direct_apps.apps = previous;
                    this.direct_apps.error = Some(text);
                }
                // Reloading the core turned the lookup off again.
                this.load_running_apps(cx);
                this.refresh(cx);
            },
        );
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{added, listed, replaced, typed_entry};

    #[test]
    fn entries_stay_distinct_whatever_their_case() {
        let apps = vec!["Game.exe".to_owned(), r"C:\Games\game.exe".to_owned()];

        assert_eq!(added(&apps, "game.EXE"), apps);
        assert!(listed(&apps, r"c:\games\GAME.exe"));
        // Narrowing or widening onto an entry that exists merges the two.
        assert_eq!(replaced(&apps, 1, "game.exe"), ["Game.exe"]);
        assert_eq!(replaced(&apps, 0, "other.exe"), ["other.exe", r"C:\Games\game.exe"]);
    }

    #[test]
    fn typed_text_must_be_a_name_or_a_full_path() {
        assert_eq!(typed_entry(" game.exe "), Ok("game.exe"));
        let full = if cfg!(windows) {
            r"C:\My Games\game.exe"
        } else {
            "/games/game"
        };
        assert_eq!(typed_entry(&format!("\"{full}\"")), Ok(full));
        for text in ["a,b", "Games/game.exe", "\"\""] {
            assert!(typed_entry(text).is_err(), "{text}");
        }
    }
}
