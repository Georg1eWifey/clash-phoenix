use crate::ui::locale::t;
use crate::ui::style;
mod chain_view;
mod data;
pub(super) mod delay;
pub(super) mod model;
mod providers_view;
mod speed;
mod views;

use self::data::ProxiesSnapshot;
use self::delay::{ActiveBatch, DelayStore};
use self::model::{
    AUTO_LAYOUT_COLUMN, ChainOverviewEntry, ClashModeKind, DelayValue, GroupHeadState, GroupSummary, Member,
    ProxyEmptyReason, build_chain_overview, calculate_columns, chain_available_groups, chain_candidates,
    current_profile_chains, current_profile_uid, effective_latency_timeout, effective_test_url, filter_and_sort,
    find_group, find_member, has_dialer_chain, is_chain_active, is_chain_editable_group_type, member_at, members,
    resolve_empty_list_reason, resolve_profile_empty_reason, resolve_visible_groups, rows_follow_delays,
};
use crate::config::{IProfiles, IVerge};
use crate::core::manager::RunningMode;
use crate::feat::{
    self, ChainAction,
    latency::{self, BatchControl},
};
use crate::ui::{kit, pane::Pane, state::Preference};
use gpui::{
    App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, ScrollStrategy, Styled as _,
    Subscription, Task, UniformListScrollHandle, Window, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    ActiveTheme as _,
    input::{InputEvent, InputState},
    v_flex,
};
use phoenix_mihomo::proxy_view::{ProxyGroupView, ProxyMemberRef, ProxyViewV1, RecordId};
use phoenix_profile::ProxyChain;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

const HEADS: Preference<HashMap<String, GroupHeadState>> = Preference::new("proxies.groups");
const ACTIVE_GROUP: Preference<String> = Preference::new("proxies.active");
const CHAIN_MODE: Preference<bool> = Preference::new("proxies.chainMode");
const CHAIN_GROUP: Preference<String> = Preference::new("proxies.chainGroup");
const CHAIN_DRAFTS: Preference<HashMap<String, Vec<String>>> = Preference::new("proxies.chainDrafts");

const DEFAULT_AUTO_DELAY_INTERVAL_MINUTES: u64 = 5;
const LOCATE_HIGHLIGHT_DURATION: Duration = Duration::from_millis(1600);

struct PendingChainClear {
    profile_uid: String,
    groups: Vec<String>,
}

impl PendingChainClear {
    fn for_profile(self, active: Option<&str>) -> Option<Self> {
        (Some(self.profile_uid.as_str()) == active).then_some(self)
    }
}

pub(crate) struct ProxiesPage {
    proxy_source: super::ProxySource,
    compact: bool,
    header: Pane<Self>,
    rail: Pane<Self>,
    toolbar: Pane<Self>,
    nodes: Pane<Self>,
    // Lifecycle and stale-reply sequencing
    active: bool,
    loaded_once: bool,
    fetch: Option<tokio::task::AbortHandle>,
    mode_job: kit::AsyncJob,
    switches: HashMap<String, tokio::task::Id>,
    pending_delays: HashMap<(String, latency::Target), kit::AsyncJob>,
    /// The hovered rail row and the timer that will open its group.
    group_hover: Option<(usize, Task<()>)>,

    // Authoritative backend snapshot
    proxy_view: Option<Arc<ProxyViewV1>>,
    proxy_view_error: Option<String>,
    mode: Option<ClashModeKind>,
    pending_mode: Option<ClashModeKind>,
    profiles: Option<phoenix_task::draft::SharedDraft<IProfiles>>,
    verge: Option<phoenix_task::draft::SharedDraft<IVerge>>,
    running_mode: RunningMode,
    chainable: HashSet<RecordId>,

    // Per-group selection from switch_proxy_node until a snapshot confirms it
    optimistic_selections: HashMap<String, String>,

    // Normal-mode state
    active_group: Option<String>,
    show_hidden_groups: bool,
    head_states: HashMap<String, GroupHeadState>,
    last_columns: usize,
    /// Width shared by one row of node cards.
    last_width: f32,
    pending_global_reveal: Option<String>,

    // Cached derived render lists
    visible_groups: Vec<GroupSummary>,
    hidden_groups_count: usize,
    /// Member positions shown in the active group, or in the chain group while in chain mode.
    rows: Vec<usize>,
    /// Scopes the ids of node cards. Groups share it, so choosing one keeps the state of cards both list.
    /// It is renewed when the group changes by itself, or a press could end as a click in the new group.
    node_list_id: usize,
    filter_valid: bool,
    located_member: Option<String>,

    // Delay measurements and active batch checks
    delays: DelayStore,
    active_batches: HashMap<String, ActiveBatch>,

    // Download speed of nodes the user tested
    speeds: HashMap<latency::Target, speed::Speed>,

    // Chain-mode state
    chain_mode: bool,
    chain_target_mode: Option<ClashModeKind>,
    chain_selected_group: Option<String>,
    chain_drafts: HashMap<String, Vec<String>>,
    chain_candidates: Vec<(RecordId, usize)>,
    chain_job: kit::AsyncJob,
    chain_replacing_index: Option<usize>,
    /// Member positions offered as a replacement. Cleared when the draft, candidates or search change.
    chain_replace_options: Option<Vec<usize>>,
    chain_confirm_enable_open: bool,
    chain_overview_open: bool,
    chain_clear_unused_confirm: Option<PendingChainClear>,

    // Providers modal state
    modal_focus: gpui::FocusHandle,
    providers_open: bool,
    updating_providers: HashSet<String>,
    providers_job: kit::AsyncJob,
    healthchecking_providers: HashSet<String>,

    // Core restart state
    restart_job: kit::AsyncJob,

    // Scroll handles and controlled inputs
    group_scroll: UniformListScrollHandle,
    group_wheel: super::wheel::Wheel,
    node_scroll: UniformListScrollHandle,
    node_wheel: super::wheel::Wheel,
    chain_node_scroll: UniformListScrollHandle,
    search_input: Entity<InputState>,
    url_input: Entity<InputState>,
    chain_replace_input: Entity<InputState>,
    pending_input_sync: bool,

    // Background timers and input subscriptions
    save_heads_task: Option<Task<()>>,
    auto_delay_task: Option<Task<()>>,
    locate_highlight_task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl ProxiesPage {
    pub(super) fn focus_search(&self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.providers_open && !self.chain_confirm_enable_open && !self.chain_overview_open {
            cx.focus_view(&self.search_input, window);
        }
    }

    pub(super) fn new(proxy_source: super::ProxySource, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("shared.placeholders.filter"))
                .clean_on_escape()
        });
        let url_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("proxies.page.placeholders.delayCheckUrl"))
                .clean_on_escape()
        });
        let chain_replace_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("shared.placeholders.filter"))
                .clean_on_escape()
        });

        cx.on_release(|page, cx| page.flush_heads(cx)).detach();
        cx.observe_self(|page, cx| {
            page.header.repaint(cx);
            page.rail.invalidate(cx);
            page.toolbar.invalidate(cx);
            page.nodes.repaint(cx);
        })
        .detach();
        let search_sub = cx.subscribe_in(
            &search_input,
            window,
            |this, entity, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = entity.read(cx).value().to_string();
                    if let Some(group) = this.current_toolbar_group_name() {
                        let head = this.head_states.entry(group).or_default();
                        if head.filter_text == text {
                            return;
                        }
                        head.filter_text = text;
                        this.schedule_save_heads(cx);
                        this.rebuild_rows();
                        this.redraw_group(cx);
                    }
                }
            },
        );

        let url_sub = cx.subscribe_in(
            &url_input,
            window,
            |this, entity, event: &InputEvent, _window, cx| match event {
                InputEvent::Change => {
                    let text = entity.read(cx).value().to_string();
                    if let Some(group) = this.current_toolbar_group_name() {
                        let head = this.head_states.entry(group).or_default();
                        if head.test_url == text {
                            return;
                        }
                        head.test_url = text;
                        this.schedule_save_heads(cx);
                        this.redraw_group(cx);
                    }
                }
                InputEvent::PressEnter { .. } => {
                    if let Some(group) = this.current_toolbar_group_name() {
                        this.check_group_delays(group, cx);
                    }
                }
                InputEvent::Focus | InputEvent::Blur => {}
            },
        );

        let replace_sub = cx.subscribe_in(
            &chain_replace_input,
            window,
            |this, _entity, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.chain_replace_options = None;
                    cx.notify();
                }
            },
        );

        Self {
            proxy_source,
            compact: false,
            header: Pane::new(cx, |page, window, cx| {
                let width = page.viewport_width(window) - super::caption::WIDTH;
                kit::page_header(page.render_title(cx), page.render_top_bar(width, cx), cx)
            }),
            rail: Pane::new(cx, |page, _, cx| page.render_rail(cx)),
            toolbar: Pane::new(cx, |page, _, cx| page.render_toolbar(cx)),
            nodes: Pane::new(cx, |page, _, cx| page.render_nodes(cx)),
            active: false,
            loaded_once: false,
            fetch: None,
            mode_job: Default::default(),
            switches: HashMap::new(),
            pending_delays: HashMap::new(),
            group_hover: None,
            proxy_view: None,
            proxy_view_error: None,
            mode: None,
            pending_mode: None,
            profiles: None,
            verge: None,
            running_mode: RunningMode::NotRunning,
            chainable: HashSet::new(),
            optimistic_selections: HashMap::new(),
            active_group: None,
            show_hidden_groups: false,
            head_states: HashMap::new(),
            last_columns: 2,
            last_width: 0.,
            pending_global_reveal: None,
            visible_groups: Vec::new(),
            hidden_groups_count: 0,
            rows: Vec::new(),
            node_list_id: 0,
            filter_valid: true,
            located_member: None,
            delays: DelayStore::default(),
            active_batches: HashMap::new(),
            speeds: HashMap::new(),
            chain_mode: CHAIN_MODE.get(cx).unwrap_or_default(),
            chain_target_mode: None,
            chain_selected_group: None,
            chain_drafts: HashMap::new(),
            chain_candidates: Vec::new(),
            chain_job: Default::default(),
            chain_replacing_index: None,
            chain_replace_options: None,
            chain_confirm_enable_open: false,
            chain_overview_open: false,
            chain_clear_unused_confirm: None,
            modal_focus: cx.focus_handle(),
            providers_open: false,
            updating_providers: HashSet::new(),
            providers_job: Default::default(),
            healthchecking_providers: HashSet::new(),
            restart_job: Default::default(),
            group_scroll: UniformListScrollHandle::new(),
            group_wheel: Default::default(),
            node_scroll: UniformListScrollHandle::new(),
            node_wheel: Default::default(),
            chain_node_scroll: UniformListScrollHandle::new(),
            search_input,
            url_input,
            chain_replace_input,
            pending_input_sync: false,
            save_heads_task: None,
            auto_delay_task: None,
            locate_highlight_task: None,
            _subscriptions: vec![search_sub, url_sub, replace_sub],
        }
    }

    pub(crate) fn refresh(&mut self, cx: &mut Context<Self>) {
        self.active = true;
        self.load_snapshot(cx);
    }

    fn refresh_snapshot(&mut self, cx: &mut Context<Self>) {
        self.proxy_source.invalidate();
        self.load_snapshot(cx);
    }

    fn load_snapshot(&mut self, cx: &mut Context<Self>) {
        if !self.active {
            return;
        }
        // Only an empty page paints a loading state at the start of a refresh.
        if self.empty_reason().is_some() {
            cx.notify();
        }
        let generation = self.proxy_source.read();
        let fetch = tokio::spawn(data::fetch_snapshot(generation.clone()));
        // The older reply would be dropped as stale. Stop it before it resolves every node.
        if let Some(superseded) = self.fetch.replace(fetch.abort_handle()) {
            superseded.abort();
        }
        let request = fetch.id();
        kit::run(cx, async move { Ok(fetch.await?) }, move |this, result, cx| {
            if !this.fetch.as_ref().is_some_and(|current| current.id() == request) {
                return;
            }
            this.fetch = None;
            if !this.proxy_source.accepts(&generation) {
                this.load_snapshot(cx);
                return;
            }
            match result {
                Ok(snapshot) => this.apply_snapshot(snapshot, cx),
                Err(err) => {
                    this.loaded_once = true;
                    this.proxy_view_error = Some(err.to_string());
                }
            }
        });
    }

    pub(crate) fn deactivate(&mut self, cx: &mut Context<Self>) {
        self.flush_heads(cx);
        self.active = false;
        self.proxy_view = None;
        if let Some(fetch) = self.fetch.take() {
            fetch.abort();
        }
        self.auto_delay_task = None;
        self.locate_highlight_task = None;
        self.group_hover = None;
        self.pending_delays.clear();
        self.located_member = None;
        self.cancel_all_delay_batches();
        self.cancel_speed_tests();
        cx.notify();
    }

    fn apply_snapshot(&mut self, snapshot: ProxiesSnapshot, cx: &Context<Self>) {
        let prev_profile_uid = current_profile_uid(self.profiles.as_deref().map(Box::as_ref));
        let new_profile_uid = current_profile_uid(Some(&snapshot.profiles));
        let prev_toolbar_group = self.current_toolbar_group_name();

        self.loaded_once = true;
        self.running_mode = snapshot.running_mode;
        self.verge = Some(snapshot.verge);
        if let Some(mode) = snapshot.mode {
            self.mode = Some(mode);
        }

        match snapshot.proxy_view {
            Ok((view, chainable)) => {
                self.proxy_view = Some(view);
                self.chainable = chainable;
                self.proxy_view_error = None;
                self.optimistic_selections
                    .retain(|group, _| self.switches.contains_key(group));
            }
            Err(err) => {
                self.proxy_view_error = Some(err);
                if self.running_mode == RunningMode::NotRunning {
                    self.proxy_view = None;
                }
            }
        }

        if prev_profile_uid != new_profile_uid {
            self.flush_heads(cx);
            let uid = new_profile_uid.as_deref().unwrap_or_default();
            self.active_group = ACTIVE_GROUP.for_profile(uid).get(cx);
            self.chain_selected_group = CHAIN_GROUP.for_profile(uid).get(cx);
            self.head_states = HEADS.for_profile(uid).get(cx).unwrap_or_default();
            self.chain_drafts = CHAIN_DRAFTS.for_profile(uid).get(cx).unwrap_or_default();
            self.optimistic_selections.clear();
            self.pending_delays.clear();
            self.cancel_all_delay_batches();
            self.delays = DelayStore::default();
            self.cancel_speed_tests();
            self.speeds.clear();
            self.switches.clear();
            self.group_hover = None;
            self.chain_target_mode = None;
            self.chain_replacing_index = None;
            self.chain_confirm_enable_open = false;
            self.chain_overview_open = false;
            self.chain_clear_unused_confirm = None;
            self.pending_input_sync = true;
        }

        self.profiles = Some(snapshot.profiles);

        if let Some(reveal_group) = self.pending_global_reveal.take()
            && self.effective_mode() == Some(ClashModeKind::Global)
            && self
                .proxy_view
                .as_ref()
                .is_some_and(|view| find_group(view, &reveal_group).is_some())
        {
            self.active_group = Some(reveal_group);
            self.pending_input_sync = true;
        }

        self.rebuild_derived();

        let next_toolbar_group = self.current_toolbar_group_name();
        if prev_toolbar_group != next_toolbar_group {
            self.pending_input_sync = true;
            self.node_list_id = self.node_list_id.wrapping_add(1);
        }

        self.reconcile_auto_delay_timer(cx);
    }

    fn reconcile_auto_delay_timer(&mut self, cx: &Context<Self>) {
        let enabled = self
            .verge
            .as_ref()
            .and_then(|v| v.enable_auto_delay_detection)
            .unwrap_or(false);
        if !self.active || !enabled {
            self.auto_delay_task = None;
            return;
        }
        if self.auto_delay_task.is_some() {
            return;
        }
        let interval_mins = self
            .verge
            .as_ref()
            .and_then(|v| v.auto_delay_detection_interval_minutes)
            .filter(|mins| *mins > 0)
            .unwrap_or(DEFAULT_AUTO_DELAY_INTERVAL_MINUTES);
        let interval = Duration::from_secs(interval_mins.saturating_mul(60));

        self.auto_delay_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(interval).await;
                let keep_going = this
                    .update(cx, |view, cx| {
                        if !view.active {
                            return false;
                        }
                        view.run_auto_delay_tick(cx);
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        }));
    }

    fn run_auto_delay_tick(&mut self, cx: &mut Context<Self>) {
        if self.effective_mode() == Some(ClashModeKind::Direct) {
            return;
        }
        let Some(group) = self.active_group_summary().cloned() else {
            return;
        };
        let Some(now_name) = group.now.as_deref() else {
            return;
        };
        let Some(view) = self.proxy_view.as_ref() else {
            return;
        };
        let Some(raw_group) = find_group(view, &group.name) else {
            return;
        };
        if self.active_batches.contains_key(&group.name) {
            return;
        }
        if let Some(target) = find_member(view, raw_group, now_name).and_then(latency::Target::of) {
            self.check_single_delay(group.name, target, cx);
        }
    }

    pub(super) fn effective_mode(&self) -> Option<ClashModeKind> {
        self.pending_mode.or(self.mode)
    }

    pub(super) fn effective_chain_editor_mode(&self) -> ClashModeKind {
        self.chain_target_mode
            .or_else(|| self.effective_mode())
            .unwrap_or(ClashModeKind::Rule)
    }

    pub(super) fn configured_layout_column(&self) -> u8 {
        self.verge
            .as_ref()
            .and_then(|v| v.proxy_layout_column)
            .filter(|c| (1..=5).contains(c))
            .unwrap_or(AUTO_LAYOUT_COLUMN)
    }

    fn viewport_width(&self, window: &Window) -> f32 {
        let size = window.viewport_size();
        let collapsed = self.verge.as_ref().is_some_and(|v| v.collapse_navbar == Some(true))
            || size.width < px(760.)
            || size.height < px(570.);
        f32::from(size.width) - if collapsed { 92. } else { 220. }
    }

    pub(super) fn effective_columns(&self, viewport_width: f32, has_side_pane: bool) -> usize {
        calculate_columns(viewport_width, Some(self.configured_layout_column()), has_side_pane)
    }

    /// Why there is nothing to list, once a snapshot has been applied.
    fn empty_reason(&self) -> Option<ProxyEmptyReason> {
        resolve_profile_empty_reason(self.profiles.as_deref().map(Box::as_ref)).or_else(|| {
            let has_groups = if self.chain_mode {
                self.effective_chain_group().is_some()
            } else {
                !self.visible_groups.is_empty()
            };
            (!has_groups).then(|| resolve_empty_list_reason(self.running_mode, self.proxy_view_error.is_some()))
        })
    }

    pub(super) fn head_state_for(&self, group_name: &str) -> GroupHeadState {
        self.head_states.get(group_name).cloned().unwrap_or_default()
    }

    pub(super) fn active_group_summary(&self) -> Option<&GroupSummary> {
        let active = self.active_group.as_deref()?;
        self.visible_groups.iter().find(|g| g.name == active)
    }

    pub(super) fn group_view(&self, name: &str) -> Option<(&ProxyViewV1, &ProxyGroupView)> {
        let view = self.proxy_view.as_deref()?;
        Some((view, find_group(view, name)?))
    }

    fn current_toolbar_group_name(&self) -> Option<String> {
        if self.chain_mode {
            self.effective_chain_group()
        } else {
            self.active_group.clone()
        }
    }

    pub(super) fn chain_editable_group_names(&self) -> Vec<String> {
        self.proxy_view
            .as_ref()
            .map_or_else(Vec::new, |view| chain_available_groups(view))
    }

    pub(super) fn effective_chain_group(&self) -> Option<String> {
        let view = self.proxy_view.as_ref()?;
        if self.effective_chain_editor_mode() == ClashModeKind::Global {
            return view.global.as_ref().map(|g| g.name.as_str().to_owned());
        }
        let mut available = view
            .groups
            .iter()
            .filter(|group| is_chain_editable_group_type(group.proxy_type.as_str()))
            .map(|group| group.name.as_str());
        let selected = self.chain_selected_group.as_deref();
        available
            .clone()
            .find(|name| Some(*name) == selected)
            .or_else(|| available.next())
            .map(str::to_owned)
    }

    pub(super) fn chain_overview_entries(&self) -> Vec<ChainOverviewEntry> {
        let Some(view) = self.proxy_view.as_ref() else {
            return Vec::new();
        };
        build_chain_overview(view, current_profile_chains(self.profiles.as_deref().map(Box::as_ref)))
    }

    pub(super) fn saved_chain_for(&self, group_name: &str) -> Option<&ProxyChain> {
        current_profile_chains(self.profiles.as_deref().map(Box::as_ref))?.get(group_name)
    }

    pub(super) fn active_chain_nodes(&self, group_name: &str) -> Option<Vec<String>> {
        let view = self.proxy_view.as_ref()?;
        let saved = self.saved_chain_for(group_name)?;
        let group = find_group(view, group_name);
        if is_chain_active(group, saved) {
            Some(saved.nodes.iter().map(|n| n.as_str().to_owned()).collect())
        } else {
            None
        }
    }

    fn profile_uid(&self) -> Option<&str> {
        self.profiles.as_ref()?.current.as_deref()
    }

    fn schedule_save_heads(&mut self, cx: &Context<Self>) {
        self.save_heads_task = Some(cx.spawn(async move |page, cx| {
            cx.background_executor().timer(Duration::from_millis(400)).await;
            let _ = page.update(cx, |page, cx| page.flush_heads(cx));
        }));
    }

    fn flush_heads(&mut self, cx: &App) {
        if self.save_heads_task.is_some() {
            self.save_heads(cx);
        }
    }

    fn save_heads(&mut self, cx: &App) {
        self.save_heads_task = None;
        if let Some(uid) = self.profile_uid() {
            HEADS.for_profile(uid).set(&self.head_states, cx);
        }
    }

    pub(super) fn chain_draft_nodes(&self, group_name: &str) -> Vec<String> {
        if let Some(draft) = self.chain_drafts.get(group_name) {
            return draft.clone();
        }
        self.saved_chain_for(group_name).map_or_else(Vec::new, |saved| {
            saved.nodes.iter().map(|n| n.as_str().to_owned()).collect()
        })
    }

    pub(super) fn chain_draft_changed(&self, group_name: &str, draft: &[String]) -> bool {
        match self.saved_chain_for(group_name) {
            Some(saved) => {
                saved.nodes.len() != draft.len()
                    || saved
                        .nodes
                        .iter()
                        .zip(draft.iter())
                        .any(|(left, right)| left.as_str() != right.as_str())
            }
            None => !draft.is_empty(),
        }
    }

    pub(super) fn chain_is_unavailable(&self, group_name: &str, draft: &[String], active_and_unchanged: bool) -> bool {
        if draft
            .iter()
            .any(|name| self.chain_candidate(group_name, name).is_none())
        {
            return true;
        }
        if !active_and_unchanged {
            return false;
        }
        let Some((view, group)) = self.group_view(group_name) else {
            return false;
        };
        let exit_node = group.current.and_then(|index| match group.members.get(index)? {
            ProxyMemberRef::Node { record_id, .. } => view.records.get(record_id),
            _ => None,
        });
        exit_node.is_some_and(|node| !has_dialer_chain(view, node, draft))
    }

    /// The node a chain through `group_name` would use for `name`.
    pub(super) fn chain_candidate(&self, group_name: &str, name: &str) -> Option<Member<'_>> {
        let (view, group) = self.group_view(group_name)?;
        let (node, _) = view.records.core(name)?;
        let (_, index) = self.chain_candidates.iter().find(|(candidate, _)| *candidate == node)?;
        member_at(view, group, *index)
    }

    fn resolve_replace_options(&mut self, cx: &App) {
        if self.chain_replacing_index.is_none() || self.chain_replace_options.is_some() {
            return;
        }
        let Some(group_name) = self.effective_chain_group() else {
            return;
        };
        let Some((view, group)) = self.group_view(&group_name) else {
            return;
        };
        let filter = super::search::Filter::plain(self.chain_replace_input.read(cx).value().trim(), false);
        let draft = self.chain_draft_nodes(&group_name);
        let options = self
            .chain_candidates
            .iter()
            .filter_map(|(_, index)| member_at(view, group, *index))
            .filter(|member| !draft.iter().any(|name| name == member.name.as_str()))
            .filter(|member| filter.matches(member.name))
            .map(|member| member.index)
            .collect();
        self.chain_replace_options = Some(options);
    }

    fn set_chain_draft(&mut self, group_name: &str, next: Vec<String>, cx: &Context<Self>) {
        self.chain_replace_options = None;
        if self.chain_draft_changed(group_name, &next) {
            self.chain_drafts.insert(group_name.to_owned(), next);
        } else {
            self.chain_drafts.remove(group_name);
        }
        if let Some(uid) = self.profile_uid() {
            CHAIN_DRAFTS.for_profile(uid).set(&self.chain_drafts, cx);
        }
    }

    pub(super) fn rebuild_derived(&mut self) {
        self.rebuild_groups();
        self.rebuild_rows();
    }

    /// Returns whether another group became active.
    fn rebuild_groups(&mut self) -> bool {
        let Some(view) = self.proxy_view.as_deref() else {
            self.visible_groups.clear();
            self.hidden_groups_count = 0;
            return false;
        };
        let mode = self.effective_mode().unwrap_or(ClashModeKind::Rule);
        let chains = current_profile_chains(self.profiles.as_deref().map(Box::as_ref));
        let (visible_groups, hidden_count) =
            resolve_visible_groups(view, mode, self.show_hidden_groups, chains, &self.optimistic_selections);
        self.visible_groups = visible_groups;
        self.hidden_groups_count = hidden_count;

        if self.active_group_summary().is_some() {
            return false;
        }
        self.active_group = self.visible_groups.first().map(|g| g.name.clone());
        self.node_list_id = self.node_list_id.wrapping_add(1);
        true
    }

    /// Only the visible list is derived, so every switch between normal and chain mode must rebuild it.
    fn rebuild_rows(&mut self) {
        self.rows = Vec::new();
        self.chain_candidates = Vec::new();
        self.chain_replace_options = None;
        self.filter_valid = true;
        let Some(name) = self.current_toolbar_group_name() else {
            return;
        };
        let Some((view, group)) = self.group_view(&name) else {
            return;
        };

        let head = self.head_state_for(&name);
        let delays = self
            .delays
            .group(&name, effective_latency_timeout(self.verge.as_deref().map(Box::as_ref)));
        let mut candidates = Vec::new();
        let rows = if self.chain_mode {
            candidates = chain_candidates(group, &self.chainable);
            let nodes = candidates
                .iter()
                .filter_map(|(_, index)| member_at(view, group, *index));
            filter_and_sort(nodes, &head, &delays)
        } else {
            filter_and_sort(members(view, group), &head, &delays)
        };
        self.filter_valid = rows.is_some();
        self.rows = rows.unwrap_or_default();
        self.chain_candidates = candidates;
    }

    /// Finished checks move rows only when the list is sorted or filtered by delay.
    fn follow_delays(&mut self, group_name: &str) {
        if self.current_toolbar_group_name().as_deref() == Some(group_name)
            && self.head_states.get(group_name).is_some_and(rows_follow_delays)
        {
            self.rebuild_rows();
        }
    }

    fn sync_inputs_to_active_group(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let head = self
            .current_toolbar_group_name()
            .map_or_else(GroupHeadState::default, |name| self.head_state_for(&name));
        self.search_input
            .update(cx, |state, cx| state.set_value(head.filter_text, window, cx));
        self.url_input
            .update(cx, |state, cx| state.set_value(head.test_url, window, cx));
        self.pending_input_sync = false;
    }

    pub(super) fn select_active_group(&mut self, group_name: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_group.as_deref() == Some(group_name.as_str()) {
            return;
        }
        if let Some(uid) = self.profile_uid() {
            ACTIVE_GROUP.for_profile(uid).set(&group_name, cx);
        }
        self.active_group = Some(group_name);
        self.located_member = None;
        self.locate_highlight_task = None;
        self.sync_inputs_to_active_group(window, cx);
        self.rebuild_rows();
        self.node_scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    pub(super) fn update_head_state(
        &mut self,
        group_name: &str,
        edit: impl FnOnce(&mut GroupHeadState),
        cx: &mut Context<Self>,
    ) {
        let entry = self.head_states.entry(group_name.to_owned()).or_default();
        edit(entry);
        self.save_heads(cx);
        self.rebuild_rows();
        self.redraw_group(cx);
    }

    pub(super) fn toggle_url_bar(&mut self, group_name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let entry = self.head_states.entry(group_name.to_owned()).or_default();
        entry.show_url_bar = !entry.show_url_bar;
        let focus_url = entry.show_url_bar;
        self.save_heads(cx);
        if focus_url {
            self.url_input.update(cx, |state, cx| state.focus(window, cx));
        }
        self.redraw_group(cx);
    }

    pub(super) fn clear_custom_test_url(&mut self, group_name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let entry = self.head_states.entry(group_name.to_owned()).or_default();
        entry.test_url.clear();
        self.save_heads(cx);
        self.url_input.update(cx, |state, cx| state.set_value("", window, cx));
        self.redraw_group(cx);
    }

    fn redraw_group(&self, cx: &mut Context<Self>) {
        if self.chain_mode {
            cx.notify();
        } else {
            self.toolbar.invalidate(cx);
            self.nodes.repaint(cx);
        }
    }

    pub(super) fn change_mode(&mut self, mode: ClashModeKind, cx: &mut Context<Self>) {
        if self.effective_mode() == Some(mode) {
            return;
        }
        self.chain_target_mode = None;
        self.pending_mode = Some(mode);
        self.rebuild_derived();
        self.pending_input_sync = true;

        let mode_str = mode.as_str().to_owned();
        self.mode_job.start(
            cx,
            async move { feat::change_clash_mode(mode_str.into()).await },
            move |this, result, cx| {
                this.pending_mode = None;
                match result {
                    Ok(()) => {
                        this.mode = Some(mode);
                        this.refresh_snapshot(cx);
                    }
                    Err(err) => {
                        kit::error(err);
                        this.rebuild_derived();
                    }
                }
            },
        );
    }

    pub(super) fn on_member_clicked(
        &mut self,
        group_name: String,
        proxy_name: String,
        unfix: bool,
        is_group: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.effective_mode() == Some(ClashModeKind::Global)
            && self
                .proxy_view
                .as_ref()
                .and_then(|v| v.global.as_ref())
                .is_some_and(|g| g.name.as_str() == group_name)
        {
            self.pending_global_reveal = is_group.then(|| proxy_name.clone());
        }
        self.switch_node(group_name, proxy_name, unfix, cx);
    }

    pub(super) fn switch_node(&mut self, group_name: String, proxy_name: String, unfix: bool, cx: &mut Context<Self>) {
        if unfix {
            self.optimistic_selections.remove(&group_name);
        } else {
            self.optimistic_selections
                .insert(group_name.clone(), proxy_name.clone());
        }
        if self.rebuild_groups() {
            self.rebuild_rows();
        }
        cx.notify();

        let group = group_name.clone();
        let request = tokio::spawn(async move { feat::switch_proxy_node(&group, &proxy_name, unfix).await });
        let request_id = request.id();
        self.switches.insert(group_name.clone(), request_id);
        // `kit::run` would redraw the page after a success, which changes nothing on it.
        cx.spawn(async move |this, cx| {
            let failure = match request.await {
                Ok(Ok(())) => None,
                Ok(Err(err)) => Some(err.to_string()),
                Err(err) => Some(err.to_string()),
            };
            let _ = this.update(cx, |this, cx| {
                if this.switches.get(&group_name).copied() != Some(request_id) {
                    return;
                }
                this.switches.remove(&group_name);
                // The backend announces a success. Until that snapshot arrives, the old one still names the previous node.
                if let Some(err) = failure {
                    this.optimistic_selections.remove(&group_name);
                    this.pending_global_reveal = None;
                    kit::error(err);
                    this.rebuild_derived();
                    this.refresh_snapshot(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn locate_current_node(&mut self, group_name: &str, cx: &mut Context<Self>) {
        let Some(now_name) = self
            .visible_groups
            .iter()
            .find(|g| g.name == group_name)
            .and_then(|g| g.now.clone())
        else {
            return;
        };
        let Some((view, group)) = self.group_view(group_name) else {
            return;
        };
        let is_current = |index: &usize| member_at(view, group, *index).is_some_and(|m| m.name.as_str() == now_name);
        let Some(member_pos) = self.rows.iter().position(is_current) else {
            return;
        };
        let row_index = member_pos / self.last_columns.max(1);
        self.node_scroll
            .scroll_to_item_strict(row_index, ScrollStrategy::Center);
        self.located_member = Some(now_name);
        self.locate_highlight_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(LOCATE_HIGHLIGHT_DURATION).await;
            let _ = this.update(cx, |view, cx| {
                view.located_member = None;
                view.locate_highlight_task = None;
                view.nodes.repaint(cx);
            });
        }));
        self.nodes.repaint(cx);
    }

    fn resolve_group_test_url(&self, group_name: &str) -> Result<String, ()> {
        let head = self.head_state_for(group_name);
        let custom = head.test_url.trim();
        if !custom.is_empty() && !latency::is_valid_url(custom) {
            kit::error(t!("proxies.feedback.warnings.invalidTestUrl"));
            return Err(());
        }
        let group_url = self
            .proxy_view
            .as_ref()
            .and_then(|v| find_group(v, group_name))
            .and_then(|g| g.test_url.as_deref());
        Ok(effective_test_url(
            custom,
            group_url,
            self.verge.as_deref().map(Box::as_ref),
        ))
    }

    /// Checks the member drawn at `index`, or the one of that name if a newer snapshot moved it.
    pub(super) fn check_member_delay(&mut self, group_name: &str, index: usize, name: &str, cx: &mut Context<Self>) {
        let target = self.group_view(group_name).and_then(|(view, group)| {
            member_at(view, group, index)
                .filter(|member| member.name.as_str() == name)
                .or_else(|| find_member(view, group, name))
                .and_then(latency::Target::of)
        });
        if let Some(target) = target {
            self.check_single_delay(group_name.to_owned(), target, cx);
        }
    }

    /// Checks one node now, also while a check of its whole group is running.
    fn check_single_delay(&mut self, group_name: String, target: latency::Target, cx: &mut Context<Self>) {
        if self.is_checked_alone(&group_name, &target) {
            return;
        }
        let Ok(test_url) = self.resolve_group_test_url(&group_name) else {
            return;
        };
        if let Some(batch) = self.active_batches.get(&group_name) {
            batch.control.skip(target.clone());
        }
        let timeout_ms = effective_latency_timeout(self.verge.as_deref().map(Box::as_ref));
        self.delays.set(&group_name, &target, DelayValue::Testing);

        let key = (group_name.clone(), target.clone());
        self.pending_delays.entry(key.clone()).or_default().start(
            cx,
            async move { Ok(latency::measure(&target, &test_url, timeout_ms).await) },
            move |this, result, _cx| {
                this.pending_delays.remove(&key);
                let value = result.map_or(DelayValue::Error, DelayValue::from_probe);
                this.delays.set(&key.0, &key.1, value);
                if !this.active_batches.contains_key(&group_name) {
                    this.follow_delays(&group_name);
                }
            },
        );
    }

    /// Whether the user asked for a check of just this node and it is still running.
    pub(super) fn is_checked_alone(&self, group_name: &str, node: &latency::Target) -> bool {
        self.pending_delays
            .keys()
            .any(|(group, pending)| group == group_name && pending == node)
    }

    /// Whether a check of the whole group leaves out nodes the search hides.
    pub(super) fn checks_only_shown(&self, group_name: &str) -> bool {
        self.current_toolbar_group_name().as_deref() == Some(group_name)
            && self
                .head_states
                .get(group_name)
                .is_some_and(|head| !head.filter_text.trim().is_empty())
    }

    pub(super) fn check_group_delays(&mut self, group_name: String, cx: &mut Context<Self>) {
        let Ok(test_url) = self.resolve_group_test_url(&group_name) else {
            return;
        };
        let Some(view) = self.proxy_view.clone() else {
            return;
        };
        let Some(raw_group) = find_group(&view, &group_name) else {
            return;
        };

        let mut tested: Vec<Member<'_>> = if self.checks_only_shown(&group_name) {
            self.rows
                .iter()
                .filter_map(|index| member_at(&view, raw_group, *index))
                .collect()
        } else if self.chain_mode {
            chain_candidates(raw_group, &self.chainable)
                .iter()
                .filter_map(|(_, index)| member_at(&view, raw_group, *index))
                .collect()
        } else {
            members(&view, raw_group).collect()
        };
        tested.retain(|member| member.supports_delay_check());
        let targets: Vec<latency::Target> = tested.iter().copied().filter_map(latency::Target::of).collect();
        if targets.is_empty() {
            return;
        }

        if let Some(previous) = self.active_batches.remove(&group_name) {
            previous.control.cancel();
            self.finish_batch(&group_name);
        }
        let retested: HashSet<&latency::Target> = targets.iter().collect();
        self.pending_delays
            .retain(|(group, node), _| group != &group_name || !retested.contains(node));

        let control = Arc::new(BatchControl::default());
        let total = targets.len();
        self.delays.mark_testing(&group_name, tested.into_iter());
        self.active_batches.insert(
            group_name.clone(),
            ActiveBatch {
                completed: 0,
                total,
                control: Arc::clone(&control),
            },
        );
        cx.notify();

        let verge = self.verge.as_deref().map(Box::as_ref);
        let timeout_ms = effective_latency_timeout(verge);
        let concurrency = verge.map_or_else(|| usize::from(latency::DEFAULT_CONCURRENCY), latency::concurrency);
        let (tx, rx) = async_channel::unbounded();
        let worker = Arc::clone(&control);
        tokio::spawn(async move {
            latency::measure_all(targets, test_url, timeout_ms, concurrency, &worker, tx).await;
        });

        cx.spawn(async move |this, cx| {
            while let Ok(first) = rx.recv().await {
                let keep_reading = this
                    .update(cx, |view, cx| {
                        let Some(batch) = view.active_batches.get_mut(&group_name) else {
                            return false;
                        };
                        if !Arc::ptr_eq(&batch.control, &control) {
                            return false;
                        }
                        for (node, probe) in std::iter::once(first).chain(std::iter::from_fn(|| rx.try_recv().ok())) {
                            batch.completed = batch.completed.saturating_add(1);
                            // The node may have been clicked after its result was sent.
                            if let Some(probe) = probe.filter(|_| !control.skips(&node)) {
                                view.delays.set(&group_name, &node, DelayValue::from_probe(probe));
                            }
                        }
                        if view.current_toolbar_group_name().as_deref() == Some(group_name.as_str()) {
                            view.redraw_group(cx);
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep_reading {
                    control.cancel();
                    return;
                }
            }

            let _ = this.update(cx, |view, cx| {
                let is_current = view
                    .active_batches
                    .get(&group_name)
                    .is_some_and(|batch| Arc::ptr_eq(&batch.control, &control));
                if !is_current {
                    return;
                }
                view.active_batches.remove(&group_name);
                view.finish_batch(&group_name);
                view.follow_delays(&group_name);
                cx.notify();
                if view.active {
                    view.refresh_snapshot(cx);
                }
            });
        })
        .detach();
    }

    fn finish_batch(&mut self, group_name: &str) {
        let pending = &self.pending_delays;
        self.delays.clear_testing_for_group(group_name, |provider, name| {
            pending.keys().any(|(group, node)| {
                group == group_name && node.name == name && node.provider.as_deref().unwrap_or_default() == provider
            })
        });
    }

    fn cancel_all_delay_batches(&mut self) {
        for (_, batch) in self.active_batches.drain() {
            batch.control.cancel();
        }
        self.delays.clear_all_testing();
    }

    // ---- Chain Mode Actions ----

    pub(super) fn set_chain_mode(&mut self, enabled: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !enabled {
            self.chain_target_mode = None;
            self.chain_replacing_index = None;
        }
        self.group_hover = None;
        self.chain_mode = enabled;
        CHAIN_MODE.set(&enabled, cx);
        self.rebuild_derived();
        self.sync_inputs_to_active_group(window, cx);
        cx.notify();
    }

    pub(super) fn select_chain_group(&mut self, group_name: String, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(uid) = self.profile_uid() {
            CHAIN_GROUP.for_profile(uid).set(&group_name, cx);
        }
        self.chain_selected_group = Some(group_name);
        self.chain_replacing_index = None;
        self.rebuild_derived();
        self.sync_inputs_to_active_group(window, cx);
        self.chain_node_scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    pub(super) fn open_chain_group(&mut self, group_name: String, window: &mut Window, cx: &mut Context<Self>) {
        self.chain_overview_open = false;
        self.chain_clear_unused_confirm = None;
        if group_name == "GLOBAL" {
            self.chain_target_mode = Some(ClashModeKind::Global);
        } else {
            self.chain_target_mode = Some(ClashModeKind::Rule);
            if let Some(uid) = self.profile_uid() {
                CHAIN_GROUP.for_profile(uid).set(&group_name, cx);
            }
            self.chain_selected_group = Some(group_name);
        }
        self.chain_mode = true;
        CHAIN_MODE.set(&true, cx);
        self.chain_replacing_index = None;
        self.rebuild_derived();
        self.sync_inputs_to_active_group(window, cx);
        cx.notify();
    }

    pub(super) fn chain_append_node(&mut self, group_name: &str, node_name: String, cx: &mut Context<Self>) {
        if self.chain_job.busy() {
            return;
        }
        let mut nodes = self.chain_draft_nodes(group_name);
        if nodes.contains(&node_name) {
            kit::notice(t!("proxies.page.chain.duplicateNode").to_string());
            return;
        }
        nodes.push(node_name);
        self.set_chain_draft(group_name, nodes, cx);
        cx.notify();
    }

    pub(super) fn chain_move_hop(&mut self, group_name: &str, from: usize, to: usize, cx: &mut Context<Self>) {
        if self.chain_job.busy() || from == to {
            return;
        }
        let mut nodes = self.chain_draft_nodes(group_name);
        if from >= nodes.len() || to >= nodes.len() {
            return;
        }
        let moved = nodes.remove(from);
        nodes.insert(to, moved);
        self.chain_replacing_index = None;
        self.set_chain_draft(group_name, nodes, cx);
        cx.notify();
    }

    pub(super) fn chain_remove_hop(&mut self, group_name: &str, index: usize, cx: &mut Context<Self>) {
        if self.chain_job.busy() {
            return;
        }
        let mut nodes = self.chain_draft_nodes(group_name);
        if index >= nodes.len() {
            return;
        }
        nodes.remove(index);
        self.chain_replacing_index = None;
        self.set_chain_draft(group_name, nodes, cx);
        cx.notify();
    }

    pub(super) fn toggle_chain_replace(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.chain_replacing_index == Some(index) {
            self.chain_replacing_index = None;
        } else {
            self.chain_replacing_index = Some(index);
            self.chain_replace_options = None;
            self.chain_replace_input.update(cx, |state, cx| {
                state.set_value("", window, cx);
                state.focus(window, cx);
            });
        }
        cx.notify();
    }

    pub(super) fn chain_replace_hop(
        &mut self,
        group_name: &str,
        index: usize,
        replacement: String,
        cx: &mut Context<Self>,
    ) {
        if self.chain_job.busy() {
            return;
        }
        let mut nodes = self.chain_draft_nodes(group_name);
        if index >= nodes.len() || nodes[index] == replacement {
            self.chain_replacing_index = None;
            cx.notify();
            return;
        }
        let was_connected_unchanged =
            self.active_chain_nodes(group_name).is_some() && !self.chain_draft_changed(group_name, &nodes);
        nodes[index] = replacement;
        self.chain_replacing_index = None;
        let all_valid = nodes
            .iter()
            .all(|name| self.chain_candidate(group_name, name).is_some());
        if was_connected_unchanged && all_valid && nodes.len() >= 2 {
            let payload = nodes.iter().map(|n| n.as_str().into()).collect();
            self.apply_chain_action(vec![group_name.to_owned()], ChainAction::Connect(payload), cx);
        } else {
            self.set_chain_draft(group_name, nodes, cx);
            cx.notify();
        }
    }

    pub(super) fn apply_chain_action(&mut self, groups: Vec<String>, action: ChainAction, cx: &mut Context<Self>) {
        let Some(profile_uid) = current_profile_uid(self.profiles.as_deref().map(Box::as_ref)) else {
            return;
        };
        self.apply_profile_chain_action(profile_uid, groups, action, cx);
    }

    fn apply_profile_chain_action(
        &mut self,
        profile_uid: String,
        groups: Vec<String>,
        action: ChainAction,
        cx: &mut Context<Self>,
    ) {
        if self.chain_job.busy() || groups.is_empty() {
            return;
        }

        // Deleting an unsaved local draft requires no backend call.
        if matches!(action, ChainAction::Delete) && groups.len() == 1 && self.saved_chain_for(&groups[0]).is_none() {
            self.chain_drafts.remove(&groups[0]);
            CHAIN_DRAFTS.for_profile(&profile_uid).set(&self.chain_drafts, cx);
            self.chain_replacing_index = None;
            cx.notify();
            return;
        }

        let is_disconnect = matches!(action, ChainAction::Disconnect);
        let clear_draft_groups = groups.clone();
        let uid_clone = profile_uid.clone();
        let group_args: Vec<tristr::alias::String> = groups.into_iter().map(Into::into).collect();
        self.chain_job.start(
            cx,
            async move { feat::set_proxy_chain(&profile_uid, &group_args, action).await },
            move |this, result, cx| match result {
                Ok(deleted) => {
                    if !is_disconnect {
                        let key = CHAIN_DRAFTS.for_profile(&uid_clone);
                        let mut drafts = key.get(cx).unwrap_or_default();
                        for name in clear_draft_groups {
                            drafts.remove(&name);
                        }
                        for name in deleted {
                            drafts.remove(name.as_str());
                        }
                        key.set(&drafts, cx);
                        if this.profile_uid() == Some(uid_clone.as_str()) {
                            this.chain_drafts = drafts;
                            this.chain_replace_options = None;
                        }
                    }
                    if this.chain_overview_entries().is_empty() {
                        this.chain_overview_open = false;
                    }
                    this.refresh_snapshot(cx);
                }
                Err(err) => {
                    kit::error(err);
                }
            },
        );
    }

    // ---- Proxy Provider Actions ----

    pub(super) fn update_provider(&mut self, name: String, cx: &mut Context<Self>) {
        if self.providers_job.busy() || !self.updating_providers.insert(name.clone()) {
            return;
        }
        cx.notify();

        let provider_name = name.clone();
        kit::run(
            cx,
            async move { data::update_single_provider(provider_name).await },
            move |this, result, cx| {
                this.updating_providers.remove(&name);
                match result {
                    Ok(()) => {
                        kit::notice(
                            t!("proxies.feedback.notifications.provider.updateSuccess").replace("{{name}}", &name),
                        );
                        this.refresh_snapshot(cx);
                    }
                    Err(err) => {
                        kit::error(crate::ui::format::template(
                            &t!("proxies.feedback.notifications.provider.updateFailed"),
                            &[("{{name}}", &name), ("{{message}}", &err.to_string())],
                        ));
                    }
                }
            },
        );
    }

    pub(super) fn update_all_providers(&self, cx: &mut Context<Self>) {
        if self.providers_job.busy() {
            return;
        }
        let names: Vec<String> = self.proxy_view.as_ref().map_or_else(Vec::new, |view| {
            view.providers.iter().map(|p| p.name.as_str().to_owned()).collect()
        });
        if names.is_empty() {
            kit::notice(t!("proxies.feedback.notifications.provider.none").to_string());
            return;
        }
        self.providers_job.start(
            cx,
            async move { Ok(data::update_all_providers(names).await) },
            move |this, result, cx| match result {
                Ok(batch) => {
                    if !batch.succeeded.is_empty() {
                        this.refresh_snapshot(cx);
                    }
                    if batch.failed.is_empty() {
                        kit::notice(t!("proxies.feedback.notifications.provider.allUpdated").to_string());
                    } else {
                        let details = batch
                            .failed
                            .iter()
                            .map(|(name, msg)| format!("{name}: {msg}"))
                            .collect::<Vec<_>>()
                            .join("; ");
                        kit::error(
                            t!("proxies.feedback.notifications.provider.genericError").replace("{{message}}", &details),
                        );
                    }
                }
                Err(err) => {
                    kit::error(
                        t!("proxies.feedback.notifications.provider.genericError")
                            .replace("{{message}}", &err.to_string()),
                    );
                }
            },
        );
    }

    pub(super) fn healthcheck_provider(&mut self, name: String, cx: &mut Context<Self>) {
        if !self.healthchecking_providers.insert(name.clone()) {
            return;
        }
        cx.notify();

        let provider_name = name.clone();
        kit::run(
            cx,
            async move { data::healthcheck_provider(provider_name).await },
            move |this, result, cx| {
                this.healthchecking_providers.remove(&name);
                match result {
                    Ok(()) => this.refresh_snapshot(cx),
                    Err(err) => kit::error(err),
                }
            },
        );
    }

    // ---- Empty-state Recovery Actions ----

    pub(super) fn restart_core(&self, cx: &mut Context<Self>) {
        if self.restart_job.busy() {
            return;
        }
        self.restart_job.start(
            cx,
            async {
                feat::restart_core().await?;
                Ok(())
            },
            |this, result, cx| {
                if let Err(err) = result {
                    kit::error(err);
                }
                this.refresh_snapshot(cx);
            },
        );
    }

    pub(super) fn open_logs_dir(&self, cx: &Context<Self>) {
        kit::run(cx, async { feat::open_logs_dir() }, |_this, result, _cx| {
            if let Err(err) = result {
                kit::error(err);
            }
        });
    }
}

impl Render for ProxiesPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.pending_input_sync {
            self.sync_inputs_to_active_group(window, cx);
        }
        self.resolve_replace_options(cx);

        let viewport_width = self.viewport_width(window);
        let compact = viewport_width < views::COMPACT_BREAKPOINT_PX;
        self.compact = compact;
        self.last_columns = self.effective_columns(viewport_width, !compact);
        self.last_width = if compact { viewport_width } else { viewport_width - 260. };

        let body = if !self.loaded_once {
            self.render_loading(cx).into_any_element()
        } else if self.effective_mode() == Some(ClashModeKind::Direct) {
            self.render_direct_mode(cx).into_any_element()
        } else if let Some(reason) = self.empty_reason() {
            self.render_empty_state(reason, cx).into_any_element()
        } else if self.chain_mode {
            self.render_chain_workspace(viewport_width, cx)
        } else {
            self.render_normal_workspace(window, cx)
        };

        let content = v_flex()
            .size_full()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .px(px(10.))
            .pb(px(10.))
            .text_size(px(style::TEXT_MD))
            .text_color(cx.theme().foreground)
            .child(body);
        v_flex()
            .relative()
            .size_full()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .child(kit::page_with_header(self.header.header(), content, cx))
            .when(self.providers_open, |this| {
                this.child(self.render_providers_modal(window, cx))
            })
            .when(self.chain_confirm_enable_open, |this| {
                this.child(self.render_chain_confirm_modal(window, cx))
            })
            .when(self.chain_overview_open, |this| {
                this.child(self.render_chain_overview_modal(window, cx))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::PendingChainClear;

    #[test]
    fn clear_unused_is_bound_to_the_profile_that_opened_it() {
        let pending = || PendingChainClear {
            profile_uid: "A".into(),
            groups: vec!["shared".into()],
        };
        assert!(pending().for_profile(Some("B")).is_none());
        assert!(pending().for_profile(None).is_none());
        assert!(
            pending()
                .for_profile(Some("A"))
                .is_some_and(|clear| clear.groups == ["shared"])
        );
    }
}
