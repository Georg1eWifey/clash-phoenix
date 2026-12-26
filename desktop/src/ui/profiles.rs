use crate::ui::locale::t;
use crate::ui::style;
mod actions;
mod ad_block;
mod cards;
mod dialogs;
mod editor;
mod enhancements;
mod form;
mod format;
mod logs;
mod session;

use std::collections::{HashMap, HashSet};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AppContext as _, Context, Div, Entity, ExternalPaths, FocusHandle, Focusable as _, FontWeight,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, Styled as _, Subscription, Window,
    div, px,
};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::{ActiveTheme as _, Disableable as _};
use phoenix_profile::PrfExtra;
use phoenix_task::draft::SharedDraft;

use self::cards::{
    render_empty_profiles, render_global_enhancements, render_profile_grid, render_virtual_profile_grid,
};
use self::dialogs::QrCodeModal;
use self::editor::{CodeEditorState, EditorTarget};
use self::enhancements::SequenceEditorState;
use self::form::ProfileFormState;
use self::logs::{DeleteConfirmation, LogViewerState};
use crate::config::{IProfiles, IVerge};
use crate::ui::kit;

const VIRTUALIZE_THRESHOLD: usize = 24;

fn add_nodes_label() -> gpui::SharedString {
    t!("profiles.page.actions.addNodes")
}

pub(super) struct ProfileCardMeta {
    pub(super) uid: String,
    pub(super) name: String,
    pub(super) is_remote: bool,
    pub(super) desc: Option<String>,
    pub(super) host: String,
    pub(super) updated: usize,
    pub(super) updated_date: String,
    pub(super) updated_datetime: String,
    pub(super) extra: Option<PrfExtra>,
    pub(super) extra_usage_label: String,
    pub(super) extra_expire_label: String,
    pub(super) extra_percent: f32,
    pub(super) update_interval: Option<u64>,
    pub(super) allow_auto_update: Option<bool>,
    pub(super) auto_update_summary: Option<String>,
    /// How many blocklists are in effect.
    pub(super) blocklists: usize,
}

enum NextUpdateState {
    Loading,
    Loaded(Option<i64>),
    Failed,
}

enum ActiveView {
    List,
    CodeEditor(Box<CodeEditorState>),
    SequenceEditor(Box<SequenceEditorState>),
}

enum ProfilesModal {
    Form(Box<ProfileFormState>),
    ConfirmDelete(DeleteConfirmation),
    Logs(LogViewerState),
    QrCode(QrCodeModal),
    AdBlock(Box<ad_block::AdBlockModal>),
}

pub(crate) struct ProfilesPage {
    profiles: SharedDraft<IProfiles>,
    cached_profiles: Vec<ProfileCardMeta>,
    profile_index_by_uid: HashMap<String, usize>,
    chain_logs: HashMap<String, Vec<(String, String)>>,
    verge: SharedDraft<IVerge>,
    /// The global extension switch being saved, and the state asked for.
    switching_extension: Option<(&'static str, bool)>,
    snapshot_job: kit::AsyncJob,
    import_baseline: Option<Option<String>>,
    load_error: Option<String>,

    url_input: Entity<InputState>,
    url_has_text: bool,
    url_focused: bool,
    grid_columns: u16,
    globals_collapsed: bool,
    dialog_focus: FocusHandle,
    dialog_open: bool,
    focus_before_dialog: Option<FocusHandle>,
    pending_url_value: Option<String>,

    import_job: kit::AsyncJob,
    import_files_job: kit::AsyncJob,
    reactivate_job: kit::AsyncJob,
    update_all_job: kit::AsyncJob,
    updating_uids: HashSet<String>,
    /// Why the last manual update of a profile failed, until the next attempt.
    update_errors: HashMap<String, String>,
    deleting_uids: HashSet<String>,
    reorder: kit::AsyncJob,
    ad_block: ad_block::PendingChange,

    switching_uid: Option<String>,
    queued_switch: Option<(String, bool)>,

    batch_mode: bool,
    selected_uids: HashSet<String>,

    show_next_update: HashSet<String>,
    next_update_times: HashMap<String, NextUpdateState>,
    next_update_jobs: HashMap<String, kit::AsyncJob>,

    active_view: ActiveView,
    modal: Option<ProfilesModal>,

    _url_subscription: Subscription,
}

impl ProfilesPage {
    pub(super) fn focus_search(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal.is_none() && matches!(self.active_view, ActiveView::List) && !self.batch_mode {
            cx.focus_view(&self.url_input, window);
        }
    }

    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let url_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("profiles.page.importForm.placeholder"))
                .clean_on_escape()
        });
        let sub_url = cx.subscribe_in(
            &url_input,
            window,
            |this, input, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => this.import_url_profile(window, cx),
                InputEvent::Change => {
                    let has_text = !input.read(cx).value().is_empty();
                    if has_text != this.url_has_text {
                        this.url_has_text = has_text;
                        cx.notify();
                    }
                }
                InputEvent::Focus => {
                    if !this.url_focused {
                        this.url_focused = true;
                        cx.notify();
                    }
                }
                InputEvent::Blur => {
                    if this.url_focused {
                        this.url_focused = false;
                        cx.notify();
                    }
                }
            },
        );
        Self {
            profiles: SharedDraft::default(),
            cached_profiles: Vec::new(),
            profile_index_by_uid: HashMap::new(),
            chain_logs: HashMap::new(),
            verge: Default::default(),
            switching_extension: None,
            snapshot_job: Default::default(),
            import_baseline: None,
            load_error: None,
            url_input,
            url_has_text: false,
            url_focused: false,
            grid_columns: 3,
            globals_collapsed: false,
            dialog_focus: cx.focus_handle(),
            dialog_open: false,
            focus_before_dialog: None,
            pending_url_value: None,
            import_job: Default::default(),
            import_files_job: Default::default(),
            reactivate_job: Default::default(),
            update_all_job: Default::default(),
            updating_uids: HashSet::new(),
            update_errors: HashMap::new(),
            deleting_uids: HashSet::new(),
            reorder: Default::default(),
            ad_block: Default::default(),
            switching_uid: None,
            queued_switch: None,
            batch_mode: false,
            selected_uids: HashSet::new(),
            show_next_update: HashSet::new(),
            next_update_times: HashMap::new(),
            next_update_jobs: HashMap::new(),
            active_view: ActiveView::List,
            modal: None,
            _url_subscription: sub_url,
        }
    }

    pub(crate) fn refresh(&self, cx: &mut Context<Self>) {
        self.load_snapshot(cx);
    }

    fn sync_pending_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(value) = self.pending_url_value.take() {
            self.url_has_text = !value.is_empty();
            self.url_input
                .update(cx, |input, cx| input.set_value(value, window, cx));
        }
        match &mut self.active_view {
            ActiveView::List => {}
            ActiveView::CodeEditor(ed) => ed.doc.sync_pending(!ed.target.is_read_only(), window, cx),
            ActiveView::SequenceEditor(seq) => seq.doc.sync_pending(false, window, cx),
        }
        if let Some(ProfilesModal::Form(form)) = self.modal.as_mut() {
            form.sync_pending(window, cx);
        }
    }

    fn sync_dialog_focus(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        if open == self.dialog_open {
            // The dialog stays open while another page is shown, but loses focus there.
            if open && !self.dialog_focus.is_rendered(window) {
                self.dialog_focus.focus(window, cx);
            }
            return;
        }
        self.dialog_open = open;
        if open {
            self.focus_before_dialog = window.focused(cx);
            self.dialog_focus.focus(window, cx);
        } else if let Some(previous) = self.focus_before_dialog.take()
            && (window.focused(cx).is_none() || self.dialog_focus.contains_focused(window, cx))
        {
            previous.focus(window, cx);
        }
    }

    fn on_page_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.batch_mode || self.dialog_open {
            return;
        }
        let key = &event.keystroke;
        match key.key.as_str() {
            "escape" => self.toggle_batch_mode(cx),
            "delete" => self.request_delete_selected(cx),
            "a" if key.modifiers.secondary(cx) => self.toggle_select_all(cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn toggle_batch_mode(&mut self, cx: &mut Context<Self>) {
        self.batch_mode = !self.batch_mode;
        self.selected_uids.clear();
        cx.notify();
    }

    fn toggle_batch_selection(&mut self, uid: &str, cx: &mut Context<Self>) {
        if !self.selected_uids.remove(uid) {
            self.selected_uids.insert(uid.to_owned());
        }
        cx.notify();
    }

    fn toggle_select_all(&mut self, cx: &mut Context<Self>) {
        let total = self.cached_profiles.len();
        if total > 0 && self.selected_uids.len() == total {
            self.selected_uids.clear();
        } else {
            self.selected_uids = self.cached_profiles.iter().map(|meta| meta.uid.clone()).collect();
        }
        cx.notify();
    }

    fn render_import_bar(&self, window: &Window, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let has_url = self.url_has_text;
        let focused = self.url_focused || self.url_input.read(cx).focus_handle(cx).is_focused(window);
        let (icon, label) = if has_url {
            ("ClearRounded", t!("shared.actions.clear"))
        } else {
            ("ContentPasteRounded", t!("profiles.page.importForm.actions.paste"))
        };
        let adornment = kit::icon_button(
            "profiles-url-action",
            kit::ButtonIcon::Compact(icon, theme.muted_foreground),
            label,
            cx,
        )
        .disabled(self.import_job.busy())
        .on_click(cx.listener(move |this, _, window, cx| {
            if has_url {
                this.url_has_text = false;
                this.url_input.update(cx, |input, cx| input.set_value("", window, cx));
                cx.notify();
            } else {
                this.paste_url_from_clipboard(window, cx);
            }
        }));

        let view = cx.entity().downgrade();
        let field = Input::new(&self.url_input)
            .disabled(self.import_job.busy())
            .on_paste(move |item, window, cx| {
                let Some(text) = item.text() else { return false };
                if !phoenix_profile::subscription::share_links::is_node_paste(&text) {
                    return false;
                }
                view.update(cx, |page, cx| page.add_nodes_from_bar(text, window, cx))
                    .is_ok()
            })
            .appearance(false)
            .text_size(px(14.))
            .line_height(px(20.))
            .pl(px(10.))
            .py_0()
            .suffix(div().mr(px(-2.)).child(adornment));

        let import_enabled = has_url && !self.import_job.busy();
        let import_btn = dialogs::small_button("profiles-import-url", t!("profiles.page.actions.import"))
            .h(px(36.))
            .px(px(14.))
            .disabled(!import_enabled)
            .when(!import_enabled, |b| {
                b.bg(theme.muted).text_color(theme.muted_foreground)
            })
            .when(self.import_job.busy(), kit::loading_button)
            .on_click(cx.listener(|this, _, window, cx| this.import_url_profile(window, cx)));

        let nodes_btn = if window.viewport_size().width < px(740.) {
            kit::icon_button(
                "profiles-add-nodes",
                kit::ButtonIcon::Regular("LinkRounded", theme.foreground),
                add_nodes_label(),
                cx,
            )
        } else {
            dialogs::outline_button("profiles-add-nodes", add_nodes_label(), cx).h(px(36.))
        }
        .disabled(self.import_job.busy())
        .on_click(cx.listener(|this, _, window, cx| {
            let text = this.url_input.read(cx).value();
            if phoenix_profile::subscription::share_links::is_node_paste(&text) {
                this.pending_url_value = Some(String::new());
                this.add_nodes_from_bar(text.to_string(), window, cx);
            } else {
                this.add_nodes_from_bar(String::new(), window, cx);
            }
        }));

        let new_btn = if has_url {
            dialogs::outline_button("profiles-new", t!("shared.actions.new"), cx)
                .h(px(36.))
                .px(px(14.))
        } else {
            dialogs::small_button("profiles-new", t!("shared.actions.new"))
                .h(px(36.))
                .px(px(14.))
        }
        .on_click(cx.listener(|this, _, window, cx| this.open_create_form(window, cx)));

        kit::row()
            .gap(px(8.))
            .px(px(12.))
            .pt(px(10.))
            .pb(px(8.))
            .flex_shrink_0()
            .w_full()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h(px(36.))
                    .rounded(px(style::RADIUS_MD))
                    .border_1()
                    .bg(theme.background)
                    .border_color(if focused { theme.primary } else { theme.border })
                    .when(!focused, |f| {
                        f.hover(|s| s.border_color(theme.foreground.opacity(0.32)))
                    })
                    .child(field),
            )
            .child(import_btn)
            .child(nodes_btn)
            .child(new_btn)
    }

    fn render_batch_bar(&self, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let total = self.cached_profiles.len();
        let selected = self.selected_uids.len();
        let all_selected = total > 0 && selected == total;
        let (icon, select_label) = if all_selected {
            ("CheckBoxRounded", t!("profiles.page.batch.actions.deselectAll"))
        } else {
            (
                if selected == 0 {
                    "CheckBoxOutlineBlankRounded"
                } else {
                    "IndeterminateCheckBoxRounded"
                },
                t!("profiles.page.batch.actions.selectAll"),
            )
        };

        kit::row()
            .gap(px(8.))
            .mx(px(12.))
            .mt(px(10.))
            .mb(px(8.))
            .px(px(10.))
            .py(px(6.))
            .rounded(px(10.))
            .bg(theme.primary.opacity(0.08))
            .border_1()
            .border_color(theme.primary.opacity(0.24))
            .flex_shrink_0()
            .justify_between()
            .child(
                kit::row()
                    .gap(px(6.))
                    .min_w_0()
                    .child(
                        kit::icon_button(
                            "batch-select-all",
                            kit::ButtonIcon::Regular(icon, if selected > 0 { theme.primary } else { theme.foreground }),
                            select_label,
                            cx,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_select_all(cx))),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(style::TEXT_MD))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.foreground)
                            .child(format!(
                                "{} {selected} / {total}",
                                t!("profiles.page.batch.summary.selected"),
                            )),
                    ),
            )
            .child(
                kit::row()
                    .gap(px(6.))
                    .flex_shrink_0()
                    .child(
                        dialogs::danger_button("batch-delete-selected", t!("shared.actions.delete"))
                            .h(px(30.))
                            .px(px(12.))
                            .disabled(selected == 0)
                            .when(selected == 0, |b| b.bg(theme.muted).text_color(theme.muted_foreground))
                            .on_click(cx.listener(|this, _, _, cx| this.request_delete_selected(cx))),
                    )
                    .child(
                        dialogs::outline_button("batch-done", t!("profiles.page.batch.actions.done"), cx)
                            .h(px(30.))
                            .px(px(12.))
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_batch_mode(cx))),
                    ),
            )
    }

    fn render_action_bar(&self, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let actions = kit::row().gap(px(4.));
        if self.batch_mode {
            return actions.child(
                dialogs::outline_button("batch-header-done", t!("profiles.page.batch.actions.done"), cx)
                    .h(px(30.))
                    .px(px(12.))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_batch_mode(cx))),
            );
        }

        let update_all_btn = if self.update_all_job.busy() {
            kit::loading_icon_button("profiles-update-all", t!("profiles.page.actions.updateAll"), 32.)
        } else {
            kit::icon_button(
                "profiles-update-all",
                kit::ButtonIcon::Regular("RefreshRounded", theme.foreground),
                t!("profiles.page.actions.updateAll"),
                cx,
            )
            .on_click(cx.listener(|this, _, _, cx| this.update_all_profiles(cx)))
        };

        let reactivate_btn = if self.reactivate_job.busy() {
            kit::loading_icon_button("profiles-reactivate", t!("profiles.page.actions.reactivate"), 32.)
        } else {
            kit::icon_button(
                "profiles-reactivate",
                kit::ButtonIcon::Regular("LocalFireDepartmentRounded", theme.primary),
                t!("profiles.page.actions.reactivate"),
                cx,
            )
            .disabled(self.switching_uid.is_some())
            .on_click(cx.listener(|this, _, _, cx| this.reactivate_profiles(true, cx)))
        };

        actions
            .child(
                kit::icon_button(
                    "profiles-batch-toggle",
                    kit::ButtonIcon::Regular("CheckBoxOutlineBlankRounded", theme.foreground),
                    t!("profiles.page.batch.title"),
                    cx,
                )
                .disabled(self.cached_profiles.is_empty())
                .on_click(cx.listener(|this, _, _, cx| this.toggle_batch_mode(cx))),
            )
            .child(update_all_btn)
            .child(
                kit::icon_button(
                    "profiles-runtime-yaml",
                    kit::ButtonIcon::Regular("TextSnippetOutlined", theme.foreground),
                    t!("profiles.page.actions.viewRuntimeConfig"),
                    cx,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    this.open_code_editor(EditorTarget::RuntimeYaml, window, cx);
                })),
            )
            .child(reactivate_btn)
            .when(self.load_error.is_some(), |actions| {
                actions.child(
                    kit::icon_button(
                        "profiles-emergency-refresh",
                        kit::ButtonIcon::Regular("WarningAmberRounded", theme.warning),
                        t!("profiles.page.feedback.tooltips.forceRefreshStaleData"),
                        cx,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.emergency_refresh(cx))),
                )
            })
    }

    fn render_error_banner(&self, error: &str, cx: &Context<Self>) -> Div {
        let retry = dialogs::outline_button("profiles-error-retry", t!("shared.actions.retry"), cx)
            .on_click(cx.listener(|this, _, _, cx| this.emergency_refresh(cx)));
        kit::banner(
            kit::Tone::Warning,
            None,
            error.to_owned(),
            Some(retry.into_any_element()),
            cx,
        )
        .mx(px(12.))
        .mb(px(8.))
        .flex_shrink_0()
    }

    fn render_list_view(&self, window: &Window, cx: &Context<Self>) -> Div {
        let top_bar = if self.batch_mode {
            self.render_batch_bar(cx)
        } else {
            self.render_import_bar(window, cx)
        };

        let mut body = kit::column().gap_0().size_full().child(top_bar);
        if let Some(error) = &self.load_error {
            body = body.child(self.render_error_banner(error, cx));
        }

        if self.cached_profiles.len() > VIRTUALIZE_THRESHOLD {
            let theme = cx.theme();
            let toggle_icon = if self.globals_collapsed {
                "ExpandLessRounded"
            } else {
                "ExpandMoreRounded"
            };
            let globals_dock = kit::column()
                .gap(px(8.))
                .flex_shrink_0()
                .px(px(12.))
                .pt(px(8.))
                .pb(px(10.))
                .border_t_1()
                .border_color(theme.border)
                .child(
                    kit::row()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(style::TEXT_SM))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.muted_foreground)
                                .child(format!(
                                    "{} / {}",
                                    t!("profiles.components.more.chips.merge"),
                                    t!("profiles.components.more.chips.script")
                                )),
                        )
                        .child(
                            kit::icon_button(
                                "toggle-globals-dock",
                                kit::ButtonIcon::Compact(toggle_icon, theme.muted_foreground),
                                if self.globals_collapsed {
                                    t!("shared.actions.showDetails")
                                } else {
                                    t!("shared.actions.hideDetails")
                                },
                                cx,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.globals_collapsed = !this.globals_collapsed;
                                cx.notify();
                            })),
                        ),
                )
                .when(!self.globals_collapsed, |dock| {
                    dock.child(render_global_enhancements(self, window, cx))
                });

            body = body.child(render_virtual_profile_grid(self, cx)).child(globals_dock);
        } else {
            let grid_or_empty = if self.cached_profiles.is_empty() && self.load_error.is_none() {
                render_empty_profiles(cx)
            } else {
                render_profile_grid(self, cx)
            };
            body = body.child(
                div()
                    .id("profiles-main-scroll")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scrollbar()
                    .child(
                        kit::column()
                            .w_full()
                            .px(px(12.))
                            .pb(px(14.))
                            .gap(px(14.))
                            .child(grid_or_empty)
                            .child(div().w_full().h(px(1.)).flex_shrink_0().bg(cx.theme().border))
                            .child(render_global_enhancements(self, window, cx)),
                    ),
            );
        }

        kit::page(t!("profiles.page.title"), self.render_action_bar(cx), body, cx)
    }
}

impl Render for ProfilesPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.modal.is_some() || !matches!(self.active_view, ActiveView::List);
        // The dialog takes focus first, so a form can then move it to its own first field.
        self.sync_dialog_focus(open, window, cx);
        self.sync_pending_inputs(window, cx);
        let mut root = div()
            .id("profiles-page-root")
            .size_full()
            .relative()
            .text_size(px(14.))
            .text_color(cx.theme().foreground)
            .drag_over::<ExternalPaths>(|style, _, _, cx| {
                style.border_2().border_dashed().border_color(cx.theme().primary)
            })
            .on_drop(cx.listener(Self::on_drop_external_files))
            .on_key_down(cx.listener(Self::on_page_key))
            .child(self.render_list_view(window, cx));
        if open {
            root = root.child(self.render_dialog(window, cx));
        }
        root
    }
}
