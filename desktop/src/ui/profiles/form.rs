use crate::ui::locale::t;
use crate::ui::style;
mod nodes;

use gpui::{
    AppContext as _, Context, Div, Entity, FontWeight, InteractiveElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::{ActiveTheme as _, Disableable as _};

use super::actions::read_text_file;
use super::dialogs;
use super::format::{default_user_agent, invalid_number, is_legacy_tls_error, validate_subscription_url};
use super::{ProfilesModal, ProfilesPage};
use crate::config::{PrfItem, PrfOption};
use crate::constants::profile::MIN_UPDATE_INTERVAL;
use crate::feat;
use crate::ui::kit;

pub(super) enum FormMode {
    Create,
    AddNodes {
        target: Option<String>,
    },
    Edit {
        uid: String,
        base_option: Option<Box<PrfOption>>,
    },
}

#[derive(Default, PartialEq, Eq)]
struct ProfileFormSnapshot {
    is_remote: bool,
    name: String,
    desc: String,
    url: String,
    user_agent: String,
    timeout: String,
    interval: String,
    with_proxy: bool,
    self_proxy: bool,
    danger_accept_invalid_certs: bool,
    allow_auto_update: bool,
}

pub(super) struct ProfileFormState {
    pub(super) mode: FormMode,
    pub(super) is_remote: bool,
    pub(super) name_input: Entity<InputState>,
    pub(super) desc_input: Entity<InputState>,
    pub(super) url_input: Entity<TextareaState>,
    pub(super) user_agent_input: Entity<InputState>,
    pub(super) timeout_input: Entity<InputState>,
    pub(super) interval_input: Entity<InputState>,
    node_input: Option<Entity<TextareaState>>,
    pub(super) with_proxy: bool,
    pub(super) self_proxy: bool,
    pub(super) danger_accept_invalid_certs: bool,
    pub(super) allow_auto_update: bool,
    rules_from: Option<String>,
    pub(super) picked_file_name: Option<String>,
    pub(super) picked_file_data: Option<String>,
    pub(super) pending_name_fill: Option<String>,
    pub(super) pending_focus: bool,
    pub(super) session: super::session::EditorSession,
    initial: ProfileFormSnapshot,
    pub(super) _subscriptions: Vec<Subscription>,
}

impl ProfileFormState {
    fn new_create(links: String, window: &mut Window, cx: &mut Context<ProfilesPage>) -> Self {
        Self::new(
            FormMode::Create,
            ProfileFormSnapshot {
                is_remote: true,
                allow_auto_update: true,
                ..Default::default()
            },
            Some(links),
            window,
            cx,
        )
    }

    fn new_edit(item: &PrfItem, window: &mut Window, cx: &mut Context<ProfilesPage>) -> Option<Self> {
        let options = item.option.as_ref();
        let mode = FormMode::Edit {
            uid: item.uid.as_ref()?.to_string(),
            base_option: options.cloned().map(Box::new),
        };
        let initial = ProfileFormSnapshot {
            is_remote: item.itype.as_deref() != Some("local"),
            name: item.name.as_deref().unwrap_or_default().to_owned(),
            desc: item.desc.as_deref().unwrap_or_default().to_owned(),
            url: item.url.as_deref().unwrap_or_default().to_owned(),
            user_agent: options
                .and_then(|o| o.user_agent.as_deref())
                .unwrap_or_default()
                .to_owned(),
            timeout: options
                .and_then(|o| o.timeout_seconds)
                .map_or_default(|n| n.to_string()),
            interval: options
                .and_then(|o| o.update_interval)
                .map_or_default(|n| n.to_string()),
            with_proxy: options.and_then(|o| o.with_proxy).unwrap_or(false),
            self_proxy: options.and_then(|o| o.self_proxy).unwrap_or(false),
            danger_accept_invalid_certs: options.and_then(|o| o.danger_accept_invalid_certs).unwrap_or(false),
            allow_auto_update: options.and_then(|o| o.allow_auto_update).unwrap_or(true),
        };
        Some(Self::new(mode, initial, None, window, cx))
    }

    fn new(
        mode: FormMode,
        initial: ProfileFormSnapshot,
        links: Option<String>,
        window: &mut Window,
        cx: &mut Context<ProfilesPage>,
    ) -> Self {
        let mut input = |placeholder: gpui::SharedString, value: &str| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .default_value(value.to_owned())
            })
        };
        let name_input = input(t!("shared.labels.name"), &initial.name);
        let desc_input = input(t!("profiles.modals.profileForm.fields.description"), &initial.desc);
        let user_agent_input = input(default_user_agent().into(), &initial.user_agent);
        let timeout_input = input("60".into(), &initial.timeout);
        let interval_input = input(MIN_UPDATE_INTERVAL.to_string().into(), &initial.interval);
        let url_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(t!("profiles.modals.profileForm.fields.subscriptionUrl"))
                .auto_grow(2, 4)
                .default_value(initial.url.clone())
        });
        let node_input = links.map(|links| {
            cx.new(|cx| {
                TextareaState::new(window, cx)
                    .placeholder("vmess://…  vless://…  trojan://…  ss://…")
                    .default_value(links)
                    .rows(3)
            })
        });
        let subscriptions = Self::subscribe_fields(
            [
                &name_input,
                &desc_input,
                &user_agent_input,
                &timeout_input,
                &interval_input,
            ],
            std::iter::once(&url_input).chain(node_input.as_ref()),
            window,
            cx,
        );
        Self {
            mode,
            is_remote: initial.is_remote,
            name_input,
            desc_input,
            url_input,
            user_agent_input,
            timeout_input,
            interval_input,
            node_input,
            with_proxy: initial.with_proxy,
            self_proxy: initial.self_proxy,
            danger_accept_invalid_certs: initial.danger_accept_invalid_certs,
            allow_auto_update: initial.allow_auto_update,
            rules_from: None,
            picked_file_name: None,
            picked_file_data: None,
            pending_name_fill: None,
            pending_focus: true,
            session: Default::default(),
            initial,
            _subscriptions: subscriptions,
        }
    }

    pub(super) fn is_dirty(&self, cx: &Context<ProfilesPage>) -> bool {
        if self.picked_file_data.is_some()
            || self.rules_from.is_some()
            || self
                .node_input
                .as_ref()
                .is_some_and(|input| !input.read(cx).value().is_empty())
        {
            return true;
        }
        let current = ProfileFormSnapshot {
            is_remote: self.is_remote,
            name: self.name_input.read(cx).value().to_string(),
            desc: self.desc_input.read(cx).value().to_string(),
            url: self.url_input.read(cx).value().to_string(),
            user_agent: self.user_agent_input.read(cx).value().to_string(),
            timeout: self.timeout_input.read(cx).value().to_string(),
            interval: self.interval_input.read(cx).value().to_string(),
            with_proxy: self.with_proxy,
            self_proxy: self.self_proxy,
            danger_accept_invalid_certs: self.danger_accept_invalid_certs,
            allow_auto_update: self.allow_auto_update,
        };
        current != self.initial
    }

    fn subscribe_fields<'a>(
        inputs: [&Entity<InputState>; 5],
        textareas: impl Iterator<Item = &'a Entity<TextareaState>>,
        window: &Window,
        cx: &mut Context<ProfilesPage>,
    ) -> Vec<Subscription> {
        let mut subs = Vec::with_capacity(inputs.len() + textareas.size_hint().0);
        for input in inputs {
            subs.push(
                cx.subscribe_in(input, window, |this, _, event: &InputEvent, _, cx| match event {
                    InputEvent::Change => {
                        if let Some(ProfilesModal::Form(form)) = this.modal.as_mut() {
                            form.session.clear_feedback();
                        }
                        cx.notify();
                    }
                    InputEvent::PressEnter { .. } => {
                        this.submit_profile_form(cx);
                    }
                    _ => {}
                }),
            );
        }
        for input in textareas {
            subs.push(cx.subscribe_in(input, window, |this, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    if let Some(ProfilesModal::Form(form)) = this.modal.as_mut() {
                        form.session.clear_feedback();
                    }
                    cx.notify();
                }
            }));
        }
        subs
    }

    pub(super) fn sync_pending(&mut self, window: &mut Window, cx: &mut Context<ProfilesPage>) {
        if self.pending_focus {
            self.pending_focus = false;
            if matches!(self.mode, FormMode::AddNodes { .. })
                && let Some(input) = &self.node_input
            {
                cx.focus_view(input, window);
            } else {
                cx.focus_view(&self.name_input, window);
            }
        }
        if let Some(file_name) = self.pending_name_fill.take() {
            let current_name = self.name_input.read(cx).value();
            if current_name.trim().is_empty() {
                self.name_input
                    .update(cx, |input, cx| input.set_value(file_name, window, cx));
            }
        }
    }

    fn frequent_interval_warning(&self, cx: &Context<ProfilesPage>) -> Option<String> {
        let raw = self.interval_input.read(cx).value();
        let minutes = raw.trim().parse::<u64>().ok()?;
        if minutes > 0 && minutes < MIN_UPDATE_INTERVAL {
            let template = t!("profiles.modals.profileForm.warnings.frequentUpdate");
            Some(template.replace("{{minutes}}", &MIN_UPDATE_INTERVAL.to_string()))
        } else {
            None
        }
    }
}

struct ParsedFormSubmission {
    mode: FormSubmitKind,
    is_remote: bool,
    name: String,
    desc: String,
    url: Option<String>,
    option: PrfOption,
    file_data: Option<String>,
    node_links: Option<String>,
    rules_from: Option<String>,
}

enum FormSubmitKind {
    Create,
    AddNodes(String),
    Edit(String),
}

fn parse_optional_u64(raw: &str, field_label: &str) -> Result<Option<u64>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    trimmed
        .parse::<u64>()
        .map(Some)
        .map_err(|_| invalid_number(field_label))
}

fn validate_and_extract_form(
    form: &ProfileFormState,
    cx: &Context<ProfilesPage>,
) -> Result<ParsedFormSubmission, String> {
    let raw_name = form.name_input.read(cx).value().trim().to_owned();
    let desc = form.desc_input.read(cx).value().trim().to_owned();
    let url_raw = form.url_input.read(cx).value().trim().to_owned();
    let ua_raw = form.user_agent_input.read(cx).value().trim().to_owned();
    let timeout_raw = form.timeout_input.read(cx).value().to_string();
    let interval_raw = form.interval_input.read(cx).value().to_string();
    let node_links = form
        .node_input
        .as_ref()
        .map(|input| input.read(cx).value().trim().to_owned())
        .filter(|text| !text.is_empty());
    if matches!(form.mode, FormMode::AddNodes { .. }) && node_links.is_none() {
        return Err(super::format::invalid_links());
    }

    if form.is_remote {
        if url_raw.is_empty() {
            return Err(t!("profiles.modals.profileForm.errors.urlRequired").to_string());
        }
        if !validate_subscription_url(&url_raw) {
            return Err(t!("profiles.page.feedback.errors.invalidUrl").to_string());
        }
    }

    let timeout_seconds = if form.is_remote {
        parse_optional_u64(&timeout_raw, &t!("profiles.modals.profileForm.fields.httpTimeout"))?.filter(|v| *v > 0)
    } else {
        None
    };

    let update_interval = if form.is_remote {
        parse_optional_u64(&interval_raw, &t!("profiles.modals.profileForm.fields.updateInterval"))?
    } else {
        None
    };

    let (mode, mut option) = match &form.mode {
        FormMode::Create | FormMode::AddNodes { target: None } => (FormSubmitKind::Create, PrfOption::default()),
        FormMode::AddNodes { target: Some(uid) } => (FormSubmitKind::AddNodes(uid.clone()), PrfOption::default()),
        FormMode::Edit { uid, base_option } => {
            // Preserve companion enhancement references (merge/script/rules/proxies/groups)
            // because `patch_profile` replaces `item.option` wholesale.
            (
                FormSubmitKind::Edit(uid.clone()),
                base_option.as_deref().cloned().unwrap_or_default(),
            )
        }
    };

    if form.is_remote {
        option.user_agent = (!ua_raw.is_empty()).then(|| ua_raw.into());
        option.timeout_seconds = timeout_seconds;
        option.update_interval = update_interval;
        option.with_proxy = Some(form.with_proxy);
        option.self_proxy = Some(form.self_proxy);
        option.danger_accept_invalid_certs = Some(form.danger_accept_invalid_certs);
        option.allow_auto_update = Some(form.allow_auto_update);
    } else {
        option.with_proxy = Some(false);
        option.self_proxy = Some(false);
    }

    let name = if raw_name.is_empty() {
        if form.is_remote {
            "remote file".to_owned()
        } else if node_links.is_some() {
            t!("profiles.modals.nodes.newProfile").to_string()
        } else {
            "local file".to_owned()
        }
    } else {
        raw_name
    };

    Ok(ParsedFormSubmission {
        mode,
        is_remote: form.is_remote,
        name,
        desc,
        url: form.is_remote.then_some(url_raw),
        option,
        file_data: (!form.is_remote).then(|| form.picked_file_data.clone()).flatten(),
        node_links,
        rules_from: form.rules_from.clone(),
    })
}

impl ProfilesPage {
    pub(super) fn open_create_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let form = ProfileFormState::new_create(String::new(), window, cx);
        self.modal = Some(ProfilesModal::Form(Box::new(form)));
        cx.notify();
    }

    pub(super) fn open_add_nodes(
        &mut self,
        target: Option<String>,
        links: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut form = ProfileFormState::new_create(links, window, cx);
        form.mode = FormMode::AddNodes { target };
        form.is_remote = false;
        form.initial.is_remote = false;
        self.modal = Some(ProfilesModal::Form(Box::new(form)));
        cx.notify();
    }

    pub(super) fn open_edit_form(&mut self, item: &PrfItem, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(form) = ProfileFormState::new_edit(item, window, cx) {
            self.modal = Some(ProfilesModal::Form(Box::new(form)));
            cx.notify();
        } else {
            kit::error(t!("profiles.modals.profileForm.errors.uidMissing"));
        }
    }

    pub(super) fn pick_local_file_for_form(&mut self, cx: &mut Context<Self>) {
        let Some(ProfilesModal::Form(form)) = self.modal.as_mut() else {
            return;
        };
        if form.session.busy() {
            return;
        }
        form.session.load.start(
            cx,
            async move {
                let picked = rfd::AsyncFileDialog::new()
                    .add_filter("YAML", &["yaml", "yml"])
                    .pick_file()
                    .await;
                let Some(handle) = picked else {
                    return Ok(None);
                };
                let name = handle.file_name();
                let content = read_text_file(handle.path()).await?;
                Ok(Some((name, content)))
            },
            |this, result, _cx| {
                let Some(ProfilesModal::Form(form)) = this.modal.as_mut() else {
                    return;
                };
                match result {
                    Ok(Some((name, content))) => {
                        form.picked_file_name = Some(name.clone());
                        form.picked_file_data = Some(content);
                        form.pending_name_fill = Some(name);
                        form.session.clear_feedback();
                    }
                    Ok(None) => {}
                    Err(err) => form.session.error = Some(err.to_string()),
                }
            },
        );
    }

    pub(super) fn submit_profile_form(&mut self, cx: &mut Context<Self>) {
        let Some(ProfilesModal::Form(form)) = self.modal.as_mut() else {
            return;
        };
        if form.session.busy() {
            return;
        }
        let extracted = match validate_and_extract_form(form, cx) {
            Ok(parsed) => parsed,
            Err(msg) => {
                form.session.error = Some(msg);
                cx.notify();
                return;
            }
        };
        let is_activating = match &extracted.mode {
            FormSubmitKind::Edit(uid) => self.profiles.current.as_deref() == Some(uid.as_str()),
            FormSubmitKind::Create => self.profiles.current.is_none(),
            FormSubmitKind::AddNodes(_) => false,
        };

        form.session.submit(
            cx,
            execute_form_submission(extracted),
            move |this, used_proxy_retry, cx| {
                this.modal = None;
                if used_proxy_retry {
                    kit::notice(t!("profiles.modals.profileForm.feedback.notifications.creationSuccess").to_string());
                } else {
                    kit::notice(t!("shared.feedback.notifications.saved").to_string());
                }
                this.refresh(cx);
                if is_activating {
                    this.reactivate_profiles(false, cx);
                }
            },
        );
    }
}

async fn execute_form_submission(sub: ParsedFormSubmission) -> anyhow::Result<bool> {
    let mut item = PrfItem {
        itype: Some(if sub.is_remote { "remote" } else { "local" }.into()),
        name: Some(sub.name.into()),
        desc: Some(sub.desc.into()),
        url: sub.url.map(Into::into),
        option: Some(sub.option),
        ..PrfItem::default()
    };
    match sub.mode {
        FormSubmitKind::Create => {
            let created = feat::create_profile(
                &item,
                sub.file_data.clone(),
                sub.node_links.clone(),
                sub.rules_from.clone(),
            );
            match created.await {
                Ok(()) => Ok(false),
                Err(initial_err) => {
                    if !sub.is_remote
                        || initial_err.code != Some("PROFILE_CREATE_FAILED")
                        || is_legacy_tls_error(&initial_err.detail)
                    {
                        return Err(initial_err.into());
                    }
                    kit::notice(t!("profiles.modals.profileForm.feedback.notifications.creationRetry").to_string());
                    let option = item.option.get_or_insert_default();
                    option.with_proxy = Some(false);
                    option.self_proxy = Some(true);
                    feat::create_profile(&item, sub.file_data, sub.node_links, sub.rules_from).await?;
                    Ok(true)
                }
            }
        }
        FormSubmitKind::AddNodes(uid) => {
            let outcome = feat::add_profile_nodes(uid, sub.node_links.unwrap_or_default()).await?;
            anyhow::ensure!(outcome.is_valid(), "{outcome}");
            Ok(false)
        }
        FormSubmitKind::Edit(uid) => {
            feat::patch_profile(uid.into(), &item).await?;
            Ok(false)
        }
    }
}

fn labeled_field(
    label: gpui::SharedString,
    required: bool,
    control: impl gpui::IntoElement,
    cx: &Context<ProfilesPage>,
) -> Div {
    let theme = cx.theme();
    kit::column()
        .gap(px(5.))
        .flex_shrink_0()
        .child(
            kit::row()
                .gap(px(3.))
                .child(
                    div()
                        .text_size(px(style::TEXT_SM))
                        .line_height(px(16.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.muted_foreground)
                        .child(label),
                )
                .when(required, |row| {
                    row.child(
                        div()
                            .text_size(px(style::TEXT_SM))
                            .line_height(px(16.))
                            .text_color(theme.danger)
                            .child("*"),
                    )
                }),
        )
        .child(control)
}

fn text_field(
    input: &Entity<InputState>,
    label: gpui::SharedString,
    unit: Option<String>,
    disabled: bool,
    cx: &Context<ProfilesPage>,
) -> Div {
    let theme = cx.theme();
    let control = div()
        .min_h(px(36.))
        .rounded(px(style::RADIUS_MD))
        .border_1()
        .border_color(theme.border)
        .bg(theme.background)
        .child(
            Input::new(input)
                .appearance(false)
                .text_size(px(14.))
                .px(px(11.))
                .py_0()
                .min_h(px(34.))
                .disabled(disabled)
                .aria_label(label.clone())
                .when_some(unit, |control, unit| {
                    control.suffix(
                        div()
                            .text_size(px(style::TEXT_SM))
                            .text_color(theme.muted_foreground)
                            .child(unit),
                    )
                }),
        );
    labeled_field(label, false, control, cx)
}

fn render_type_segmented(is_remote: bool, disabled: bool, cx: &Context<ProfilesPage>) -> Div {
    let theme = cx.theme();
    let mut group = dialogs::segments(cx);
    for (target_remote, id, icon, label) in [
        (
            true,
            "form-type-remote",
            "LanguageRounded",
            t!("profiles.modals.profileForm.types.remote"),
        ),
        (
            false,
            "form-type-local",
            "TextSnippetOutlined",
            t!("profiles.modals.profileForm.types.local"),
        ),
    ] {
        let active = is_remote == target_remote;
        let color = if active { theme.primary } else { theme.muted_foreground };
        group = group.child(
            dialogs::segment(id, active, cx)
                .when(!disabled, |tab| {
                    tab.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(ProfilesModal::Form(form)) = this.modal.as_mut() {
                            form.is_remote = target_remote;
                            form.session.clear_feedback();
                            cx.notify();
                        }
                    }))
                })
                .when(disabled, |tab| tab.opacity(0.6))
                .child(kit::material(icon, 16., color))
                .child(label),
        );
    }

    labeled_field(t!("profiles.modals.profileForm.fields.type"), false, group, cx)
}

fn render_remote_fields(form: &ProfileFormState, compact: bool, cx: &Context<ProfilesPage>) -> Div {
    let theme = cx.theme();
    let disabled = form.session.save.busy();
    let url_control = div()
        .rounded(px(style::RADIUS_MD))
        .border_1()
        .border_color(theme.border)
        .bg(theme.background)
        .px(px(2.))
        .py(px(2.))
        .child(
            Textarea::new(&form.url_input)
                .appearance(false)
                .text_size(px(13.5))
                .min_h(px(52.))
                .disabled(disabled),
        );

    let timeout_field = text_field(
        &form.timeout_input,
        t!("profiles.modals.profileForm.fields.httpTimeout"),
        Some(t!("shared.units.seconds").to_string()),
        disabled,
        cx,
    );
    let interval_field = text_field(
        &form.interval_input,
        t!("profiles.modals.profileForm.fields.updateInterval"),
        Some(t!("shared.units.minutes").to_string()),
        disabled,
        cx,
    );

    let mut fields = kit::column()
        .gap(px(12.))
        .child(labeled_field(
            t!("profiles.modals.profileForm.fields.subscriptionUrl"),
            true,
            url_control,
            cx,
        ))
        .child(text_field(
            &form.user_agent_input,
            t!("profiles.modals.profileForm.fields.userAgent"),
            None,
            disabled,
            cx,
        ))
        .child(
            div()
                .grid()
                .grid_cols(if compact { 1 } else { 2 })
                .gap(px(10.))
                .child(timeout_field)
                .child(interval_field),
        );

    if let Some(warning) = form.frequent_interval_warning(cx) {
        fields = fields.child(
            kit::row()
                .items_start()
                .gap(px(8.))
                .px(px(10.))
                .py(px(8.))
                .rounded(px(style::RADIUS_MD))
                .bg(theme.warning.opacity(0.10))
                .border_1()
                .border_color(theme.warning.opacity(0.3))
                .child(kit::material("WarningAmberRounded", 16., theme.warning))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(style::TEXT_SM))
                        .line_height(px(18.))
                        .text_color(theme.warning)
                        .child(warning),
                ),
        );
    }

    let toggles = kit::column()
        .gap(px(2.))
        .p(px(8.))
        .rounded(px(style::RADIUS_MD))
        .bg(theme.muted.opacity(0.45))
        .border_1()
        .border_color(theme.border)
        .child(render_form_switch(
            "form-auto-update",
            t!("profiles.modals.profileForm.fields.allowAutoUpdate"),
            form.allow_auto_update,
            disabled,
            false,
            cx.listener(|this, checked: &bool, _, cx| {
                if let Some(ProfilesModal::Form(form)) = this.modal.as_mut() {
                    form.allow_auto_update = *checked;
                    form.session.confirm_discard = false;
                    cx.notify();
                }
            }),
            cx,
        ))
        .child(render_form_switch(
            "form-with-proxy",
            t!("profiles.modals.profileForm.fields.useSystemProxy"),
            form.with_proxy,
            disabled,
            false,
            cx.listener(|this, checked: &bool, _, cx| {
                if let Some(ProfilesModal::Form(form)) = this.modal.as_mut() {
                    form.with_proxy = *checked;
                    if *checked {
                        form.self_proxy = false;
                    }
                    form.session.confirm_discard = false;
                    cx.notify();
                }
            }),
            cx,
        ))
        .child(render_form_switch(
            "form-self-proxy",
            t!("profiles.modals.profileForm.fields.useClashProxy"),
            form.self_proxy,
            disabled,
            false,
            cx.listener(|this, checked: &bool, _, cx| {
                if let Some(ProfilesModal::Form(form)) = this.modal.as_mut() {
                    form.self_proxy = *checked;
                    if *checked {
                        form.with_proxy = false;
                    }
                    form.session.confirm_discard = false;
                    cx.notify();
                }
            }),
            cx,
        ))
        .child(render_form_switch(
            "form-invalid-certs",
            t!("profiles.modals.profileForm.fields.acceptInvalidCerts"),
            form.danger_accept_invalid_certs,
            disabled,
            true,
            cx.listener(|this, checked: &bool, _, cx| {
                if let Some(ProfilesModal::Form(form)) = this.modal.as_mut() {
                    form.danger_accept_invalid_certs = *checked;
                    form.session.confirm_discard = false;
                    cx.notify();
                }
            }),
            cx,
        ));

    fields.child(toggles)
}

fn render_form_switch(
    id: &'static str,
    label: gpui::SharedString,
    checked: bool,
    disabled: bool,
    danger: bool,
    on_change: impl Fn(&bool, &mut Window, &mut gpui::App) + 'static,
    cx: &Context<ProfilesPage>,
) -> Div {
    let text_color = if danger && checked {
        cx.theme().danger
    } else {
        cx.theme().foreground
    };
    kit::row()
        .justify_between()
        .gap(px(10.))
        .px(px(6.))
        .min_h(px(34.))
        .child(
            div()
                .min_w_0()
                .flex_1()
                .text_size(px(style::TEXT_MD))
                .text_color(text_color)
                .child(label),
        )
        .child(dialogs::focus_ring(kit::toggle(id, checked, !disabled, cx, on_change), cx).tab_stop(!disabled))
}

fn render_local_file_picker(form: &ProfileFormState, cx: &Context<ProfilesPage>) -> Div {
    let theme = cx.theme();
    let picked = if form.session.load.busy() {
        t!("shared.statuses.loading")
    } else {
        form.picked_file_name.clone().unwrap_or_default().into()
    };
    let control = kit::row()
        .gap(px(10.))
        .p(px(8.))
        .rounded(px(style::RADIUS_MD))
        .bg(theme.muted.opacity(0.45))
        .border_1()
        .border_color(theme.border)
        .child(
            dialogs::outline_button("form-pick-yaml", t!("profiles.components.fileInput.chooseFile"), cx)
                .h(px(30.))
                .disabled(form.session.busy())
                .on_click(cx.listener(|this, _, _, cx| this.pick_local_file_for_form(cx))),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(style::TEXT_MD))
                .text_color(if picked.is_empty() {
                    theme.muted_foreground
                } else {
                    theme.foreground
                })
                .truncate()
                .child(if picked.is_empty() { "YAML / YML".into() } else { picked }),
        );
    labeled_field(t!("profiles.components.fileInput.chooseFile"), false, control, cx)
}

pub(super) fn render_form_modal(
    form: &ProfileFormState,
    page: &ProfilesPage,
    window: &Window,
    cx: &Context<ProfilesPage>,
) -> Div {
    let adding = matches!(form.mode, FormMode::AddNodes { .. });
    let existing = matches!(form.mode, FormMode::AddNodes { target: Some(_) });
    let title = match form.mode {
        FormMode::AddNodes { .. } => super::add_nodes_label(),
        FormMode::Create => t!("profiles.modals.profileForm.title.create"),
        FormMode::Edit { .. } => t!("profiles.modals.profileForm.title.edit"),
    };
    let disabled = form.session.busy();
    let compact = window.viewport_size().width < px(580.);
    let short = window.viewport_size().height < px(620.);
    let mut body = kit::column()
        .gap(px(if short { 8. } else { 12. }))
        .px(px(18.))
        .py(px(14.));
    let name = || text_field(&form.name_input, t!("shared.labels.name"), None, disabled, cx);
    if let FormMode::AddNodes { target } = &form.mode {
        let destination = nodes::profile_picker(page, nodes::Picker::Destination, target.as_deref(), disabled, cx);
        body = if existing {
            body.child(destination)
        } else if short {
            body.child(
                div()
                    .grid()
                    .grid_cols(2)
                    .gap(px(10.))
                    .child(destination.min_w_0())
                    .child(name().min_w_0()),
            )
        } else {
            body.child(destination).child(name())
        };
    } else {
        body = body
            .child(render_type_segmented(form.is_remote, disabled, cx))
            .child(name());
    }
    if !adding {
        body = body.child(text_field(
            &form.desc_input,
            t!("profiles.modals.profileForm.fields.description"),
            None,
            disabled,
            cx,
        ));
        if form.is_remote {
            body = body.child(render_remote_fields(form, compact, cx));
        } else if matches!(form.mode, FormMode::Create) {
            body = body.child(render_local_file_picker(form, cx));
        }
    }
    if let Some(input) = &form.node_input {
        body = body.child(nodes::links_field(input, adding, short, disabled, cx));
        if !existing && (!page.cached_profiles.is_empty() || form.rules_from.is_some()) {
            body = body.child(nodes::profile_picker(
                page,
                nodes::Picker::Rules,
                form.rules_from.as_deref(),
                disabled,
                cx,
            ));
        }
        body = body.children(nodes::hint(form, page, cx));
    }
    let preferred_height = match form.mode {
        FormMode::AddNodes { target: Some(_) } if short => 380.,
        FormMode::AddNodes { target: Some(_) } => 420.,
        FormMode::AddNodes { .. } if page.cached_profiles.is_empty() => 490.,
        FormMode::AddNodes { .. } => 562.,
        FormMode::Create if form.is_remote => 760.,
        FormMode::Create => 648.,
        FormMode::Edit { .. } if form.is_remote => 660.,
        FormMode::Edit { .. } => 326.,
    };
    let save_label = if existing {
        super::add_nodes_label()
    } else {
        t!("shared.actions.save")
    };

    dialogs::surface(cx)
        .w(px(440.))
        .h(px(preferred_height))
        .child(dialogs::header_with_extra(title, div(), !disabled, cx))
        .when(form.session.confirm_discard, |root| {
            root.child(dialogs::confirm_discard(cx))
        })
        .child(
            div()
                .id("profile-form-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scrollbar()
                .child(body),
        )
        // Outside the scrolling fields, so an error stays visible in a small window.
        .when_some(form.session.error.as_deref(), |root, error| {
            root.child(dialogs::error_banner(error, None, cx).mx(px(16.)).mb(px(10.)))
        })
        .child(
            dialogs::actions(cx)
                .child(
                    dialogs::outline_button("cancel-profile-form", t!("shared.actions.cancel"), cx)
                        .disabled(disabled)
                        .on_click(cx.listener(|this, _, _, cx| this.dismiss_dialog(cx))),
                )
                .child(
                    dialogs::primary_button("save-profile-form", save_label)
                        .disabled(disabled)
                        .when(form.session.save.busy(), kit::loading_button)
                        .on_click(cx.listener(|this, _, _, cx| this.submit_profile_form(cx))),
                ),
        )
}
