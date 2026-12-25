//! Programs that never use the proxy. Every change applies at once.

use std::{collections::HashMap, path::Path, sync::Arc};

use gpui::{
    Context, Div, IntoElement as _, ParentElement as _, SharedString, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{ActiveTheme as _, Disableable as _, button::ButtonVariants as _};

use super::form::{SectionForm, TextInput, follow};
use super::widgets::{card_title, delete_button, segments, status_pill};
use super::{NetworkSettings, Snapshot};
use crate::config::IVerge;
use crate::feat::{ProcessLookup, RunningApp, list_running_apps, program_name};
use crate::ui::{
    kit::{self, Tone},
    locale::t,
    style::TEXT_MD,
};

/// What is typed into the editor. Nothing is loaded into these inputs.
#[derive(Clone, Default, PartialEq)]
pub(super) struct Typed {
    name: String,
    search: String,
}
follow!(Typed { name, search });

pub(super) struct State {
    apps: Vec<String>,
    save: kit::AsyncJob,
    pick: kit::AsyncJob,
    error: Option<SharedString>,
    pub(super) typed: SectionForm<Typed>,
    name: TextInput,
    search: TextInput,
    /// Full paths seen since launch, by lowercase program name, to offer one exact file.
    paths: HashMap<String, String>,
    running: Option<Running>,
}

/// The open list of running programs.
#[derive(Default)]
struct Running {
    lookup: Arc<ProcessLookup>,
    apps: Vec<RunningApp>,
    load: kit::AsyncJob,
    error: Option<SharedString>,
}

impl State {
    pub(super) fn new(window: &mut Window, cx: &mut Context<NetworkSettings>) -> Self {
        let mut typed = SectionForm::new("direct-apps", Typed::default(), |view| &mut view.direct_apps.typed);
        Self {
            apps: Vec::new(),
            save: kit::AsyncJob::default(),
            pick: kit::AsyncJob::default(),
            error: None,
            name: typed.line("game.exe", |typed| &mut typed.name, window, cx),
            search: typed.filter(
                t!("settings.modals.directApps.search"),
                |typed| &mut typed.search,
                window,
                cx,
            ),
            typed,
            paths: HashMap::new(),
            running: None,
        }
    }

    pub(super) fn load(&mut self, snap: &Snapshot) {
        // While saving, the list already shows what was asked for.
        if !self.save.busy() {
            let apps = snap.verge.direct_apps.iter().flatten();
            self.apps = apps.map(ToString::to_string).collect();
        }
    }

    pub(super) fn close(&mut self) {
        self.running = None;
        self.error = None;
    }

    fn busy(&self) -> bool {
        self.save.busy() || self.pick.busy()
    }

    /// The path to offer for a listed program name.
    fn path(&self, name: &str) -> Option<String> {
        self.paths.get(&name.to_lowercase()).cloned()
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
fn typed_entry(text: &str) -> Result<&str, SharedString> {
    // Copying a path from the file manager wraps it in quotes.
    let entry = text.trim().trim_matches('"').trim();
    let usable = phoenix_config_render::direct_app_rule(entry).is_some();
    if usable && (!is_path(entry) || Path::new(entry).is_absolute()) {
        Ok(entry)
    } else {
        Err(t!("settings.modals.directApps.messages.invalid"))
    }
}

/// A name with its path underneath, both cut off rather than pushing the controls away.
fn label(name: String, path: Option<String>, cx: &gpui::App) -> Div {
    kit::column()
        .gap_0()
        .flex_1()
        .min_w(px(160.))
        .child(div().truncate().text_size(px(TEXT_MD)).child(kit::name(name)))
        .children(path.map(|path| kit::muted(path, cx).truncate()))
}

impl NetworkSettings {
    pub(super) fn render_direct_apps(&self, cx: &Context<Self>) -> Div {
        let state = &self.direct_apps;
        let busy = state.busy();
        let applying = state.save.busy().then(|| {
            kit::row()
                .child(kit::spinner(cx.theme().foreground).size_3p5())
                .child(kit::muted(t!("settings.modals.directApps.applying"), cx))
                .into_any_element()
        });
        let unused = (self.snap.clash.get_mode().as_deref() == Some("global"))
            .then(|| t!("settings.modals.directApps.globalMode"));
        let notes = [(Tone::Warning, unused), (Tone::Error, state.error.clone())];
        let list = kit::card(cx)
            .child(card_title(
                t!("settings.modals.directApps.listTitle"),
                Some(t!("settings.modals.directApps.description")),
                applying,
                cx,
            ))
            .children(
                notes
                    .into_iter()
                    .filter_map(|(tone, note)| Some(kit::banner(tone, None, note?, None, cx))),
            )
            .when(state.apps.is_empty(), |list| {
                list.child(kit::muted(t!("settings.modals.directApps.empty"), cx))
            })
            .children(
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
        let shown_path = one_file.then(|| entry.to_owned());
        let choices = shown_path.clone().or_else(|| self.direct_apps.path(entry)).map(|path| {
            let usable = phoenix_config_render::direct_app_rule(&path).is_some();
            let any = name.clone();
            segments(
                &format!("direct-app-{index}"),
                [
                    (false, t!("settings.modals.directApps.anyCopy"), !one_file, busy),
                    (
                        true,
                        t!("settings.modals.directApps.thisFile"),
                        one_file,
                        busy || !usable,
                    ),
                ],
                move |view, exact, cx| {
                    if *exact != one_file {
                        let state = &mut view.direct_apps;
                        // Remember the file, so the entry can be narrowed to it again.
                        state.paths.insert(any.to_lowercase(), path.clone());
                        let entry = if *exact { &path } else { &any };
                        let next = replaced(&state.apps, index, entry);
                        view.save_direct_apps(next, cx);
                    }
                },
                cx,
            )
        });
        let remove = delete_button(("direct-app-remove", index))
            .disabled(busy)
            .on_click(cx.listener(move |this, _, _, cx| {
                let mut next = this.direct_apps.apps.clone();
                if index < next.len() {
                    next.remove(index);
                    this.save_direct_apps(next, cx);
                }
            }));
        kit::row()
            .flex_wrap()
            .justify_end()
            .child(label(name, shown_path, cx))
            .children(choices)
            .child(remove)
    }

    fn add_direct_app_card(&self, busy: bool, cx: &Context<Self>) -> Div {
        let state = &self.direct_apps;
        let running_label = if state.running.is_some() {
            t!("settings.modals.directApps.hideRunning")
        } else {
            t!("settings.modals.directApps.fromRunning")
        };
        let running = kit::button("direct-apps-running", running_label)
            .primary()
            .on_click(cx.listener(|this, _, _, cx| this.toggle_running_apps(cx)));
        let browse = kit::button("direct-apps-browse", t!("settings.modals.directApps.browse"))
            .ghost()
            .disabled(busy)
            .when(state.pick.busy(), kit::loading_button)
            .on_click(cx.listener(|this, _, _, cx| this.browse_direct_app(cx)));
        let add = kit::button("direct-apps-add", t!("settings.modals.directApps.add"))
            .ghost()
            .disabled(busy)
            .on_click(cx.listener(|this, _, _, cx| this.add_typed_app(cx)));
        kit::card(cx)
            .child(card_title(t!("settings.modals.directApps.addTitle"), None, None, cx))
            .child(kit::row().flex_wrap().child(running).child(browse))
            .child(kit::row().child(state.name.fill(busy)).child(add))
            .children(
                state
                    .running
                    .as_ref()
                    .map(|running| self.running_apps(running, busy, cx)),
            )
    }

    fn running_apps(&self, running: &Running, busy: bool, cx: &Context<Self>) -> Div {
        let state = &self.direct_apps;
        let query = state.typed.value().search.to_lowercase();
        let found = |text: &str| text.to_lowercase().contains(&query);
        let rows: Vec<Div> = running
            .apps
            .iter()
            .enumerate()
            .filter(|(_, app)| found(&app.name) || app.path.as_deref().is_some_and(found))
            .map(|(index, app)| {
                let added =
                    listed(&state.apps, &app.name) || app.path.as_ref().is_some_and(|path| listed(&state.apps, path));
                let (name, path) = (app.name.clone(), app.path.clone());
                let row = kit::row().child(label(name.clone(), path.clone(), cx));
                if added {
                    row.child(status_pill(t!("settings.modals.directApps.added"), Tone::Success, cx))
                } else {
                    row.child(
                        kit::button(("direct-app-pick", index), t!("settings.modals.directApps.add"))
                            .ghost()
                            .disabled(busy)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.add_program(&name, path.as_deref(), cx);
                            })),
                    )
                }
            })
            .collect();
        let loading = running.load.busy();
        let refresh = kit::button("direct-apps-refresh", t!("shared.actions.refresh"))
            .ghost()
            .when(loading, kit::loading_button)
            .on_click(cx.listener(|this, _, _, cx| this.load_running_apps(cx)));
        let note = match &running.error {
            Some(error) => Some(kit::banner(Tone::Error, None, error.clone(), None, cx)),
            None if !rows.is_empty() => None,
            None if loading => Some(kit::muted(t!("shared.statuses.loading"), cx)),
            None => Some(kit::muted(t!("shared.statuses.empty"), cx)),
        };
        kit::column()
            .gap_2()
            .pt_2()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(kit::muted(t!("settings.modals.directApps.runningHint"), cx))
            .child(kit::row().child(state.search.fill(false)).child(refresh))
            .children(note)
            .children(rows)
    }

    fn toggle_running_apps(&mut self, cx: &mut Context<Self>) {
        if self.direct_apps.running.is_some() {
            self.direct_apps.close();
            cx.notify();
        } else {
            self.direct_apps.running = Some(Running::default());
            self.load_running_apps(cx);
        }
    }

    fn load_running_apps(&self, cx: &mut Context<Self>) {
        let Some(running) = &self.direct_apps.running else {
            return;
        };
        // Closing the list drops its job, and a late reply with it.
        running
            .load
            .start(cx, list_running_apps(Arc::clone(&running.lookup)), |this, result, _| {
                let state = &mut this.direct_apps;
                let Some(running) = &mut state.running else {
                    return;
                };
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
                    Err(err) => running.error = Some(err.to_string().into()),
                }
            });
    }

    /// Add a program by name, remembering where it is so the entry can be narrowed to that file.
    fn add_program(&mut self, name: &str, path: Option<&str>, cx: &mut Context<Self>) {
        if phoenix_config_render::direct_app_rule(name).is_none() {
            return kit::error(t!("settings.modals.directApps.messages.invalid"));
        }
        if let Some(path) = path {
            self.direct_apps.paths.insert(name.to_lowercase(), path.to_owned());
        }
        self.save_direct_apps(added(&self.direct_apps.apps, name), cx);
        cx.notify();
    }

    pub(super) fn add_typed_app(&mut self, cx: &mut Context<Self>) {
        let state = &mut self.direct_apps;
        let text = state.typed.value().name.clone();
        if text.is_empty() || state.busy() {
            return;
        }
        match typed_entry(&text) {
            Ok(entry) => {
                let next = added(&state.apps, entry);
                state.typed.edit(|typed| typed.name.clear());
                self.save_direct_apps(next, cx);
            }
            Err(error) => kit::error(error),
        }
        cx.notify();
    }

    fn browse_direct_app(&self, cx: &mut Context<Self>) {
        if self.direct_apps.pick.busy() {
            return;
        }
        self.direct_apps.pick.run(
            cx,
            async {
                let dialog = rfd::AsyncFileDialog::new();
                #[cfg(windows)]
                let dialog = dialog.add_filter("Programs", &["exe"]);
                Ok(dialog
                    .pick_file()
                    .await
                    .map(|file| file.path().to_string_lossy().into_owned()))
            },
            |this, picked, cx| {
                if let Some(path) = picked {
                    this.add_program(program_name(&path), Some(&path), cx);
                }
            },
        );
    }

    fn save_direct_apps(&mut self, next: Vec<String>, cx: &mut Context<Self>) {
        let state = &mut self.direct_apps;
        if state.save.busy() || next == state.apps {
            return;
        }
        let patch = IVerge {
            direct_apps: Some(next.iter().map(|app| app.as_str().into()).collect()),
            ..IVerge::default()
        };
        let previous = std::mem::replace(&mut state.apps, next);
        state.error = None;
        state.save.start(
            cx,
            async move { Ok(crate::feat::patch_verge_config(patch).await?) },
            |this, result, cx| {
                if let Err(err) = result {
                    let text = format!("{}: {err}", t!("shared.feedback.notifications.common.saveFailed"));
                    kit::error(&text);
                    this.direct_apps.apps = previous;
                    this.direct_apps.error = Some(text.into());
                }
                // Reloading the core turned the lookup off again.
                this.load_running_apps(cx);
                this.refresh(cx);
            },
        );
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
