//! Quick rule editor for a single connection, ported from
//! `src/components/connection/connection-rule-dialog.tsx`.

mod logic;

use phoenix_logging::{Type, logging};
use std::sync::Arc;

use anyhow::{Context as _, anyhow};
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    ActiveTheme as _, Disableable as _, IconName, Selectable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState},
    radio::Radio,
    scroll::ScrollableElement as _,
};
use phoenix_mihomo::models::Connection;

use super::{
    format,
    kit::{self, Tone, button, column, muted, row, run},
    locale::t,
    style,
};
use crate::{
    config::{Config, rules::RuleTarget},
    core::validate::ValidationOutcome,
    feat,
};
use logic::{Condition, ExistingRule, Targets};

/// Emitted when the editor should close, after cancelling or saving.
pub(crate) struct Dismiss;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Domain,
    Process,
    Source,
    Destination,
}

impl Kind {
    const ALL: [Self; 4] = [Self::Domain, Self::Process, Self::Source, Self::Destination];

    fn label(self) -> SharedString {
        match self {
            Self::Domain => t!("connections.ruleDialog.domain"),
            Self::Process => t!("connections.components.fields.process"),
            Self::Source => t!("connections.ruleDialog.sourceIp"),
            Self::Destination => t!("connections.ruleDialog.destinationIp"),
        }
    }

    const fn target(self, targets: &Targets) -> Option<&Condition> {
        match self {
            Self::Domain => targets.domain.as_ref(),
            Self::Process => targets.process.as_ref(),
            Self::Source => targets.source.as_ref(),
            Self::Destination => targets.destination.as_ref(),
        }
    }

    const fn edits_ip(self) -> bool {
        matches!(self, Self::Source | Self::Destination)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scope {
    Exact,
    Suffix,
    Root,
}

/// Active profile captured when the editor loaded; saving is refused if it changes.
#[derive(Clone)]
struct Destination {
    target: RuleTarget,
    profile_name: String,
}

struct Loaded {
    destination: Destination,
    rules: Vec<String>,
    policies: Vec<String>,
    rule_mode: bool,
}

/// Derived from the draft on every render so validation always matches the inputs.
struct Draft {
    condition: Option<Condition>,
    invalid_domain: bool,
    invalid_ip: bool,
    existing: Option<ExistingRule>,
}

pub(crate) struct QuickRule {
    proxy_source: super::ProxySource,
    connection: Arc<Connection>,
    targets: Targets,
    root_domain: Option<String>,
    kind: Kind,
    scope: Scope,
    input: Entity<InputState>,
    policy: Option<String>,
    loaded: Option<Loaded>,
    loading: bool,
    saving: bool,
    error: Option<String>,
    _subscription: Subscription,
}

impl EventEmitter<Dismiss> for QuickRule {}

fn policy_label(policy: &str) -> SharedString {
    match policy {
        "DIRECT" => t!("proxies.components.enums.policies.DIRECT"),
        "REJECT" => t!("proxies.components.enums.policies.REJECT"),
        _ => policy.to_owned().into(),
    }
}

// `t!` reads a UI-thread catalog, so translated messages are passed into these futures.
async fn load(no_profile: String, proxies: super::proxy_source::ProxyRead) -> anyhow::Result<Loaded> {
    let profiles = Config::profiles().await.data_arc();
    let target = RuleTarget::current(&profiles).ok_or_else(|| anyhow!(no_profile))?;
    let profile_name = profiles
        .get_item(&target.profile_uid)?
        .name
        .as_deref()
        .filter(|name| !name.is_empty())
        .unwrap_or(&target.profile_uid)
        .to_owned();
    let destination = Destination { target, profile_name };
    let content = feat::read_profile_file(&destination.target.rules_uid).await?;
    let rules = logic::rules(&content)?;
    let mut policies = vec!["DIRECT".to_owned(), "REJECT".to_owned()];
    // Like the web dialog, an unavailable proxy view only limits the choices to built-in policies.
    match proxies.load().await {
        Ok(view) => {
            let groups = if view.groups.is_empty() {
                view.global.as_slice()
            } else {
                view.groups.as_slice()
            };
            for group in groups {
                let name = group.name.to_string();
                if !policies.contains(&name) {
                    policies.push(name);
                }
            }
        }
        Err(err) => logging!(warn, Type::Config, "quick rule: proxy view unavailable: {err}"),
    }
    let rule_mode = Config::clash()
        .await
        .data_arc()
        .get_mode()
        .is_none_or(|mode| mode == "rule");
    Ok(Loaded {
        destination,
        rules,
        policies,
        rule_mode,
    })
}

async fn save(
    destination: Destination,
    condition: Condition,
    policy: String,
    changed: String,
) -> anyhow::Result<ValidationOutcome> {
    feat::update_rules(destination.target, changed, |content| {
        logic::save(content, &condition, &policy).context("failed to update the rule extension")
    })
    .await
}

impl QuickRule {
    pub(super) fn new(
        connection: Arc<Connection>,
        proxy_source: super::ProxySource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let targets = logic::targets(&connection.metadata);
        let root_domain = targets
            .domain
            .as_ref()
            .and_then(|domain| logic::root_domain(&domain.value))
            .filter(|root| {
                targets
                    .domain
                    .as_ref()
                    .is_some_and(|d| !d.value.eq_ignore_ascii_case(root))
            });
        let kind = Kind::ALL
            .into_iter()
            .find(|kind| kind.target(&targets).is_some())
            .unwrap_or(Kind::Domain);
        let initial = kind.target(&targets).map_or_default(|t| t.value.clone());
        let input = cx.new(|cx| InputState::new(window, cx).default_value(initial));
        let subscription = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.on_input_change(cx);
                cx.notify();
            }
        });
        let mut this = Self {
            proxy_source,
            connection,
            targets,
            root_domain,
            kind,
            input,
            scope: Scope::Exact,
            policy: None,
            loaded: None,
            loading: false,
            saving: false,
            error: None,
            _subscription: subscription,
        };
        this.reload(cx);
        this
    }

    fn reload(&mut self, cx: &Context<Self>) {
        self.loading = true;
        self.error = None;
        let no_profile = t!("connections.ruleDialog.noProfile").to_string();
        let proxies = self.proxy_source.read();
        run(cx, load(no_profile, proxies.clone()), move |this, result, cx| {
            if !this.proxy_source.accepts(&proxies) {
                this.reload(cx);
                return;
            }
            this.loading = false;
            match result {
                Ok(loaded) => {
                    let initial = this.kind.target(&this.targets).and_then(|target| {
                        logic::find(&loaded.rules, target).or_else(|| {
                            (this.kind == Kind::Domain)
                                .then(|| {
                                    logic::find(
                                        &loaded.rules,
                                        &Condition {
                                            kind: "DOMAIN-SUFFIX",
                                            value: target.value.clone(),
                                        },
                                    )
                                })
                                .flatten()
                        })
                    });
                    this.scope = if initial.as_ref().is_some_and(|rule| rule.kind == "DOMAIN-SUFFIX") {
                        Scope::Suffix
                    } else {
                        Scope::Exact
                    };
                    this.policy = initial.map(|rule| rule.policy);
                    this.loaded = Some(loaded);
                }
                Err(err) => this.error = Some(err.to_string()),
            }
        });
    }

    const fn blocked(&self) -> bool {
        self.loading || self.saving || self.loaded.is_none()
    }

    fn host(&self) -> &str {
        self.targets.domain.as_ref().map_or("", |domain| domain.value.as_str())
    }

    fn find(&self, condition: &Condition) -> Option<ExistingRule> {
        logic::find(&self.loaded.as_ref()?.rules, condition)
    }

    fn draft(&self, cx: &App) -> Draft {
        let input = self.input.read(cx).value().to_string();
        let selected = self.kind.target(&self.targets);
        let editing_domain = self.kind == Kind::Domain && self.scope == Scope::Suffix;
        let invalid_domain = editing_domain && !logic::is_rule_domain(&input, self.host());
        let ip_rule = self
            .kind
            .edits_ip()
            .then(|| logic::ip_rule(&input, self.kind == Kind::Source))
            .flatten();
        let invalid_ip = self.kind.edits_ip() && ip_rule.is_none();
        let condition = if self.kind.edits_ip() {
            ip_rule
        } else {
            selected.map(|selected| match (self.kind, self.scope) {
                (Kind::Domain, Scope::Exact) => selected.clone(),
                (Kind::Domain, Scope::Suffix) => Condition {
                    kind: "DOMAIN-SUFFIX",
                    value: input.trim().to_owned(),
                },
                (Kind::Domain, Scope::Root) => Condition {
                    kind: "DOMAIN-SUFFIX",
                    value: self.root_domain.clone().unwrap_or_default(),
                },
                _ => selected.clone(),
            })
        };
        let existing = condition
            .as_ref()
            .filter(|_| !invalid_domain && !invalid_ip)
            .and_then(|c| self.find(c));
        Draft {
            condition,
            invalid_domain,
            invalid_ip,
            existing,
        }
    }

    fn on_input_change(&mut self, cx: &App) {
        let value = self.input.read(cx).value().to_string();
        let condition = if self.kind.edits_ip() {
            logic::ip_rule(&value, self.kind == Kind::Source)
        } else if logic::is_rule_domain(&value, self.host()) {
            Some(Condition {
                kind: "DOMAIN-SUFFIX",
                value: value.trim().to_owned(),
            })
        } else {
            None
        };
        if let Some(rule) = condition.and_then(|condition| self.find(&condition)) {
            self.policy = Some(rule.policy);
        }
    }

    fn set_input(&self, value: String, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| input.set_value(value, window, cx));
    }

    fn select_kind(&mut self, kind: Kind, window: &mut Window, cx: &mut Context<Self>) {
        let target = kind.target(&self.targets).cloned();
        let rule = target.as_ref().and_then(|target| {
            self.find(target).or_else(|| {
                (kind == Kind::Domain)
                    .then(|| {
                        self.find(&Condition {
                            kind: "DOMAIN-SUFFIX",
                            value: target.value.clone(),
                        })
                    })
                    .flatten()
            })
        });
        self.set_input(target.map_or_default(|t| t.value), window, cx);
        self.kind = kind;
        self.scope = if rule.as_ref().is_some_and(|rule| rule.kind == "DOMAIN-SUFFIX") {
            Scope::Suffix
        } else {
            Scope::Exact
        };
        self.policy = rule.map(|rule| rule.policy);
        cx.notify();
    }

    fn select_scope(&mut self, scope: Scope, window: &mut Window, cx: &mut Context<Self>) {
        self.scope = scope;
        self.set_input(self.host().to_owned(), window, cx);
        let rule = self.targets.domain.as_ref().and_then(|domain| {
            self.find(&Condition {
                kind: if scope == Scope::Exact {
                    "DOMAIN"
                } else {
                    "DOMAIN-SUFFIX"
                },
                value: if scope == Scope::Root {
                    self.root_domain.clone().unwrap_or_default()
                } else {
                    domain.value.clone()
                },
            })
        });
        self.policy = rule.map(|rule| rule.policy);
        cx.notify();
    }

    fn can_save(&self, draft: &Draft) -> bool {
        let available = self
            .loaded
            .as_ref()
            .zip(self.policy.as_ref())
            .is_some_and(|(loaded, policy)| loaded.policies.contains(policy));
        !self.blocked() && draft.condition.is_some() && !draft.invalid_domain && !draft.invalid_ip && available
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        let draft = self.draft(cx);
        if !self.can_save(&draft) {
            return;
        }
        let (Some(condition), Some(policy), Some(destination)) = (
            draft.condition,
            self.policy.clone(),
            self.loaded.as_ref().map(|loaded| loaded.destination.clone()),
        ) else {
            return;
        };
        let unsupported = |value: &str| value.contains(['\r', '\n', ',']);
        if unsupported(&condition.value) || unsupported(&policy) {
            self.error = Some(t!("connections.ruleDialog.unsupportedValue").to_string());
            cx.notify();
            return;
        }
        self.saving = true;
        self.error = None;
        cx.notify();
        let changed = t!("connections.ruleDialog.profileChanged").to_string();
        run(cx, save(destination, condition, policy, changed), |this, result, cx| {
            this.saving = false;
            match result {
                Ok(outcome) if outcome.is_valid() => {
                    kit::notice(t!("connections.ruleDialog.saved"));
                    cx.emit(Dismiss);
                }
                Ok(_) => this.error = Some(t!("connections.ruleDialog.applyFailed").to_string()),
                Err(err) => this.error = Some(err.to_string()),
            }
        });
    }

    fn dismiss(&self, cx: &mut Context<Self>) {
        if !self.saving {
            cx.emit(Dismiss);
        }
    }

    fn field(label: SharedString, body: impl IntoElement) -> impl IntoElement {
        column()
            .gap_1()
            .child(
                div()
                    .text_size(px(style::TEXT_SM))
                    .font_weight(FontWeight::MEDIUM)
                    .child(label),
            )
            .child(body)
    }

    fn read_only(value: &str, cx: &App) -> impl IntoElement {
        div()
            .w_full()
            .px_3()
            .py_1p5()
            .rounded(px(style::RADIUS_SM))
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().muted)
            .text_size(px(style::TEXT_MD))
            .overflow_hidden()
            .text_ellipsis()
            .whitespace_nowrap()
            .child(value.to_owned())
    }

    fn render_kinds(&self, cx: &Context<Self>) -> impl IntoElement {
        let blocked = self.blocked();
        let unavailable = t!("connections.ruleDialog.unavailable");
        Self::field(
            t!("connections.ruleDialog.matchBy"),
            row().flex_wrap().children(Kind::ALL.into_iter().map(|kind| {
                let available = kind.target(&self.targets).is_some();
                let label: SharedString = if available {
                    kind.label()
                } else {
                    format!("{} · {unavailable}", kind.label()).into()
                };
                Button::new(("quick-rule-kind", kind as usize))
                    .small()
                    .outline()
                    .label(label)
                    .selected(self.kind == kind)
                    .disabled(blocked || !available)
                    .on_click(cx.listener(move |this, _, window, cx| this.select_kind(kind, window, cx)))
            })),
        )
    }

    fn render_value(&self, draft: &Draft, cx: &Context<Self>) -> AnyElement {
        let metadata = &self.connection.metadata;
        if self.kind == Kind::Process {
            let selected = self.kind.target(&self.targets);
            return column()
                .when(!metadata.process.trim().is_empty(), |el| {
                    el.child(Self::field(
                        Kind::Process.label(),
                        Self::read_only(&metadata.process, cx),
                    ))
                })
                .when_some(selected.filter(|s| s.kind == "PROCESS-PATH"), |el, selected| {
                    el.child(Self::field(
                        t!("connections.ruleDialog.fullPath"),
                        Self::read_only(&selected.value, cx),
                    ))
                })
                .into_any_element();
        }
        let editing = self.kind.edits_ip() || (self.kind == Kind::Domain && self.scope == Scope::Suffix);
        let domain_scoped = self.kind == Kind::Domain && self.scope != Scope::Exact;
        let label = if domain_scoped {
            t!("connections.ruleDialog.matchingDomain")
        } else {
            self.kind.label()
        };
        let value: AnyElement = if editing {
            Input::new(&self.input)
                .small()
                .disabled(self.blocked())
                .into_any_element()
        } else {
            let value = match self.scope {
                Scope::Root if self.kind == Kind::Domain => self.root_domain.clone().unwrap_or_default(),
                _ => draft.condition.as_ref().map_or_default(|c| c.value.clone()),
            };
            Self::read_only(&value, cx).into_any_element()
        };
        let danger = cx.theme().danger;
        column()
            .gap_1()
            .child(Self::field(label, value))
            .when(domain_scoped, |el| {
                el.child(muted(
                    format::template(
                        &t!("connections.ruleDialog.connectionHost"),
                        &[("{{host}}", self.host())],
                    ),
                    cx,
                ))
            })
            .when(draft.invalid_domain, |el| {
                el.child(
                    div()
                        .text_size(px(style::TEXT_SM))
                        .text_color(danger)
                        .child(t!("connections.ruleDialog.invalidDomain")),
                )
            })
            .when(draft.invalid_ip, |el| {
                el.child(
                    div()
                        .text_size(px(style::TEXT_SM))
                        .text_color(danger)
                        .child(t!("connections.ruleDialog.invalidIp")),
                )
            })
            .into_any_element()
    }

    fn render_scope(&self, cx: &Context<Self>) -> impl IntoElement {
        let blocked = self.blocked();
        let mut options = vec![
            (Scope::Exact, t!("connections.ruleDialog.exactDomain")),
            (Scope::Suffix, t!("connections.ruleDialog.allSubdomains")),
        ];
        if let Some(root) = &self.root_domain {
            options.push((
                Scope::Root,
                format::template(&t!("connections.ruleDialog.rootDomain"), &[("{{domain}}", root)]).into(),
            ));
        }
        Self::field(
            t!("connections.ruleDialog.domainScope"),
            column().gap_1p5().children(options.into_iter().map(|(scope, label)| {
                Radio::new(("quick-rule-scope", scope as usize))
                    .label(label)
                    .checked(self.scope == scope)
                    .disabled(blocked)
                    .on_click(cx.listener(move |this, _: &bool, window, cx| this.select_scope(scope, window, cx)))
            })),
        )
    }

    fn render_policies(&self, cx: &Context<Self>) -> impl IntoElement {
        let blocked = self.blocked();
        let policies = self.loaded.as_ref().map_or_default(|loaded| loaded.policies.clone());
        let unavailable = self
            .policy
            .as_ref()
            .filter(|policy| self.loaded.is_some() && !policies.contains(policy));
        let chips = unavailable
            .into_iter()
            .map(|policy| (policy.clone(), false))
            .chain(policies.iter().map(|policy| (policy.clone(), true)));
        Self::field(
            t!("rules.modals.editor.form.labels.proxyPolicy"),
            column()
                .gap_1()
                .child(
                    row()
                        .flex_wrap()
                        .children(chips.enumerate().map(|(index, (policy, available))| {
                            let selected = self.policy.as_deref() == Some(policy.as_str());
                            Button::new(("quick-rule-policy", index))
                                .small()
                                .outline()
                                .label(policy_label(&policy))
                                .selected(selected)
                                .disabled(blocked || !available)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.policy = Some(policy.clone());
                                    cx.notify();
                                }))
                        })),
                )
                .when(unavailable.is_some(), |el| {
                    el.child(
                        div()
                            .text_size(px(style::TEXT_SM))
                            .text_color(cx.theme().danger)
                            .child(t!("connections.ruleDialog.policyUnavailable")),
                    )
                }),
        )
    }

    fn render_error(&self, error: &str, cx: &Context<Self>) -> impl IntoElement {
        let retry = (self.loaded.is_none() && !self.loading).then(|| {
            button("quick-rule-retry", t!("shared.actions.retry"))
                .on_click(cx.listener(|this, _, _, cx| this.reload(cx)))
                .into_any_element()
        });
        kit::banner(Tone::Error, None, error.to_owned(), retry, cx)
    }
}

impl Render for QuickRule {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let draft = self.draft(cx);
        let modifying = draft.existing.is_some();
        let title = if modifying {
            t!("connections.ruleDialog.modifyTitle")
        } else {
            t!("connections.ruleDialog.title")
        };
        let hint = match self.kind {
            Kind::Source => Some(t!("connections.ruleDialog.sourceHint")),
            Kind::Destination => Some(t!("connections.ruleDialog.destinationHint")),
            Kind::Process if self.targets.process.as_ref().is_some_and(|p| p.kind == "PROCESS-PATH") => {
                Some(t!("connections.ruleDialog.processPathHint"))
            }
            Kind::Process => Some(t!("connections.ruleDialog.processNameHint")),
            Kind::Domain => None,
        };
        let destination = self.loaded.as_ref().map(|loaded| {
            let template = if modifying {
                t!("connections.ruleDialog.editDestination")
            } else {
                t!("connections.ruleDialog.destination")
            };
            format::template(&template, &[("{{name}}", &loaded.destination.profile_name)])
        });
        let rule_mode_hint = self.loaded.as_ref().is_some_and(|loaded| !loaded.rule_mode);
        let can_save = self.can_save(&draft);
        let save_label = if modifying {
            t!("connections.ruleDialog.saveAndApply")
        } else {
            t!("connections.ruleDialog.addAndApply")
        };
        let theme = cx.theme();
        let (border, background, foreground) = (theme.border, theme.background, theme.foreground);

        div()
            .size_full()
            .min_w(px(600.))
            .min_h(px(500.))
            .flex()
            .flex_col()
            .text_size(px(style::TEXT_MD))
            .text_color(foreground)
            .bg(background)
            .child(
                row()
                    .gap_3()
                    .px_4()
                    .py_3()
                    .border_b_1()
                    .border_color(border)
                    .child(
                        Button::new("quick-rule-back")
                            .small()
                            .ghost()
                            .icon(IconName::ChevronLeft)
                            .tooltip(t!("shared.actions.cancel"))
                            .disabled(self.saving)
                            .on_click(cx.listener(|this, _, _, cx| this.dismiss(cx))),
                    )
                    .child(kit::heading(title)),
            )
            .child(
                div()
                    .id("quick-rule-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .child(
                        column()
                            .gap_4()
                            .p_4()
                            .child(self.render_kinds(cx))
                            .child(self.render_value(&draft, cx))
                            .when(self.kind == Kind::Domain && self.targets.domain.is_some(), |el| {
                                el.child(self.render_scope(cx))
                            })
                            .when_some(hint, |el, hint| el.child(muted(hint, cx)))
                            .child(self.render_policies(cx))
                            .when(self.loading, |el| el.child(muted(SharedString::from("…"), cx)))
                            .when(rule_mode_hint, |el| {
                                el.child(kit::banner(
                                    Tone::Neutral,
                                    None,
                                    t!("connections.ruleDialog.ruleModeHint"),
                                    None,
                                    cx,
                                ))
                            })
                            .when_some(self.error.clone(), |el, error| el.child(self.render_error(&error, cx)))
                            .child(
                                column()
                                    .gap_0p5()
                                    .when_some(destination, |el, text| el.child(muted(text, cx)))
                                    .child(muted(t!("connections.ruleDialog.newConnections"), cx)),
                            ),
                    ),
            )
            .child(
                row()
                    .justify_end()
                    .px_4()
                    .py_3()
                    .border_t_1()
                    .border_color(border)
                    .child(
                        button("quick-rule-cancel", t!("shared.actions.cancel"))
                            .ghost()
                            .disabled(self.saving)
                            .on_click(cx.listener(|this, _, _, cx| this.dismiss(cx))),
                    )
                    .child(
                        button("quick-rule-save", save_label)
                            .primary()
                            .disabled(!can_save)
                            .when(self.saving, kit::loading_button)
                            .on_click(cx.listener(|this, _, _, cx| this.submit(cx))),
                    ),
            )
    }
}
