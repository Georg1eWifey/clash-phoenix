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

use super::kit::{self, button, column, muted, row, run, tr};
use crate::{cmd, core::validate::ValidationOutcome};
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

    fn label(self) -> String {
        match self {
            Self::Domain => tr("connections.ruleDialog.domain", "Domain"),
            Self::Process => tr("connections.components.fields.process", "Process"),
            Self::Source => tr("connections.ruleDialog.sourceIp", "Source IP"),
            Self::Destination => tr("connections.ruleDialog.destinationIp", "Destination IP"),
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
    profile_uid: String,
    profile_name: String,
    rules_uid: String,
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

fn format_name(template: String, key: &str, value: &str) -> String {
    template.replace(&format!("{{{{{key}}}}}"), value)
}

fn policy_label(policy: &str) -> String {
    match policy {
        "DIRECT" | "REJECT" => tr(&format!("proxies.components.enums.policies.{policy}"), policy),
        _ => policy.to_owned(),
    }
}

// `tr` reads a UI-thread catalog, so translated messages are passed into these futures.
async fn load(no_profile: String) -> anyhow::Result<Loaded> {
    let profiles = cmd::get_profiles().await?;
    let current = profiles.current.as_ref().and_then(|uid| {
        profiles
            .items
            .iter()
            .flatten()
            .find(|item| item.uid.as_ref() == Some(uid))
    });
    let destination = current
        .and_then(|item| {
            let rules_uid = item.option.as_ref()?.rules.as_ref()?.to_string();
            let profile_uid = item.uid.as_ref()?.to_string();
            let profile_name = item
                .name
                .as_deref()
                .filter(|name| !name.is_empty())
                .unwrap_or(&profile_uid)
                .to_owned();
            Some(Destination {
                profile_uid,
                profile_name,
                rules_uid,
            })
        })
        .ok_or_else(|| anyhow!(no_profile))?;
    let content = cmd::read_profile_file(destination.rules_uid.clone()).await?;
    let rules = logic::rules(&content)?;
    let mut policies = vec!["DIRECT".to_owned(), "REJECT".to_owned()];
    // Like the web dialog, an unavailable proxy view only limits the choices to built-in policies.
    match cmd::get_proxy_view().await {
        Ok(view) => {
            let groups = if view.groups.is_empty() {
                view.global.into_iter().collect()
            } else {
                view.groups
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
    let rule_mode = cmd::get_clash_mode().await?.is_none_or(|mode| mode == "rule");
    Ok(Loaded {
        destination,
        rules,
        policies,
        rule_mode,
    })
}

async fn ensure_destination(destination: &Destination, changed: &str) -> anyhow::Result<()> {
    let profiles = cmd::get_profiles().await?;
    let current = profiles.current.as_ref().and_then(|uid| {
        profiles
            .items
            .iter()
            .flatten()
            .find(|item| item.uid.as_ref() == Some(uid))
    });
    let unchanged = profiles.current.as_deref() == Some(destination.profile_uid.as_str())
        && current.and_then(|item| item.option.as_ref()?.rules.as_deref()) == Some(destination.rules_uid.as_str());
    if !unchanged {
        anyhow::bail!(changed.to_owned());
    }
    Ok(())
}

async fn save(
    destination: Destination,
    condition: Condition,
    policy: String,
    changed: String,
) -> anyhow::Result<ValidationOutcome> {
    ensure_destination(&destination, &changed).await?;
    let content = cmd::read_profile_file(destination.rules_uid.clone()).await?;
    let updated = logic::save(&content, &condition, &policy).context("failed to update the rule extension")?;
    ensure_destination(&destination, &changed).await?;
    Ok(cmd::save_profile_file(destination.rules_uid, Some(updated)).await?)
}

impl QuickRule {
    pub(crate) fn new(connection: Arc<Connection>, window: &mut Window, cx: &mut Context<Self>) -> Self {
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
        let no_profile = tr(
            "connections.ruleDialog.noProfile",
            "No active profile with an editable rule extension is available.",
        );
        run(cx, load(no_profile), |this, result, _| {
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
            self.error = Some(tr(
                "connections.ruleDialog.unsupportedValue",
                "This value contains characters that cannot be used in a quick rule.",
            ));
            cx.notify();
            return;
        }
        self.saving = true;
        self.error = None;
        cx.notify();
        let changed = tr(
            "connections.ruleDialog.profileChanged",
            "The active profile changed. Close this dialog and add the rule again.",
        );
        run(cx, save(destination, condition, policy, changed), |this, result, cx| {
            this.saving = false;
            match result {
                Ok(outcome) if outcome.is_valid() => {
                    kit::notice(tr(
                        "connections.ruleDialog.saved",
                        "Rule saved and configuration applied.",
                    ));
                    cx.emit(Dismiss);
                }
                Ok(_) => {
                    this.error = Some(tr(
                        "connections.ruleDialog.applyFailed",
                        "The rule could not be applied. Your selection has been kept.",
                    ))
                }
                Err(err) => this.error = Some(err.to_string()),
            }
        });
    }

    fn dismiss(&self, cx: &mut Context<Self>) {
        if !self.saving {
            cx.emit(Dismiss);
        }
    }

    fn field(label: String, body: impl IntoElement) -> impl IntoElement {
        column()
            .gap_1()
            .child(div().text_size(px(12.)).font_weight(FontWeight::MEDIUM).child(label))
            .child(body)
    }

    fn read_only(value: &str, cx: &App) -> impl IntoElement {
        div()
            .w_full()
            .px_3()
            .py_1p5()
            .rounded(px(6.))
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().muted)
            .text_size(px(13.))
            .overflow_hidden()
            .text_ellipsis()
            .whitespace_nowrap()
            .child(value.to_owned())
    }

    fn render_kinds(&self, cx: &Context<Self>) -> impl IntoElement {
        let blocked = self.blocked();
        let unavailable = tr("connections.ruleDialog.unavailable", "Not available");
        Self::field(
            tr("connections.ruleDialog.matchBy", "Match by"),
            row().flex_wrap().children(Kind::ALL.into_iter().map(|kind| {
                let available = kind.target(&self.targets).is_some();
                let label = if available {
                    kind.label()
                } else {
                    format!("{} · {unavailable}", kind.label())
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
                        tr("connections.ruleDialog.fullPath", "Full path"),
                        Self::read_only(&selected.value, cx),
                    ))
                })
                .into_any_element();
        }
        let editing = self.kind.edits_ip() || (self.kind == Kind::Domain && self.scope == Scope::Suffix);
        let domain_scoped = self.kind == Kind::Domain && self.scope != Scope::Exact;
        let label = if domain_scoped {
            tr("connections.ruleDialog.matchingDomain", "Matching domain")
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
                    format_name(
                        tr(
                            "connections.ruleDialog.connectionHost",
                            "Current connection domain: {{host}}",
                        ),
                        "host",
                        self.host(),
                    ),
                    cx,
                ))
            })
            .when(draft.invalid_domain, |el| {
                el.child(div().text_size(px(12.)).text_color(danger).child(tr(
                    "connections.ruleDialog.invalidDomain",
                    "Enter the current domain or a parent domain with at least two labels.",
                )))
            })
            .when(draft.invalid_ip, |el| {
                el.child(div().text_size(px(12.)).text_color(danger).child(tr(
                    "connections.ruleDialog.invalidIp",
                    "Enter a valid IP/prefix length: 0–32 for IPv4 or 0–128 for IPv6.",
                )))
            })
            .into_any_element()
    }

    fn render_scope(&self, cx: &Context<Self>) -> impl IntoElement {
        let blocked = self.blocked();
        let mut options = vec![
            (
                Scope::Exact,
                tr("connections.ruleDialog.exactDomain", "Only this domain"),
            ),
            (
                Scope::Suffix,
                tr(
                    "connections.ruleDialog.allSubdomains",
                    "This domain and all its subdomains",
                ),
            ),
        ];
        if let Some(root) = &self.root_domain {
            options.push((
                Scope::Root,
                format_name(
                    tr(
                        "connections.ruleDialog.rootDomain",
                        "Root domain and all its subdomains ({{domain}})",
                    ),
                    "domain",
                    root,
                ),
            ));
        }
        Self::field(
            tr("connections.ruleDialog.domainScope", "Domain scope"),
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
            tr("rules.modals.editor.form.labels.proxyPolicy", "Proxy Policy"),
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
                    el.child(div().text_size(px(12.)).text_color(cx.theme().danger).child(tr(
                        "connections.ruleDialog.policyUnavailable",
                        "This policy is no longer available. Choose another policy.",
                    )))
                }),
        )
    }

    fn render_error(&self, error: &str, cx: &Context<Self>) -> impl IntoElement {
        let danger = cx.theme().danger;
        row()
            .justify_between()
            .p_3()
            .rounded(px(8.))
            .border_1()
            .border_color(danger.opacity(0.4))
            .bg(danger.opacity(0.08))
            .text_size(px(13.))
            .text_color(danger)
            .child(div().flex_1().min_w_0().child(error.to_owned()))
            .when(self.loaded.is_none() && !self.loading, |el| {
                el.child(
                    button("quick-rule-retry", tr("shared.actions.retry", "Retry"))
                        .on_click(cx.listener(|this, _, _, cx| this.reload(cx))),
                )
            })
    }
}

impl Render for QuickRule {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let draft = self.draft(cx);
        let modifying = draft.existing.is_some();
        let title = if modifying {
            tr("connections.ruleDialog.modifyTitle", "Modify rule")
        } else {
            tr("connections.ruleDialog.title", "Add rule…")
        };
        let hint = match self.kind {
            Kind::Source => Some(tr(
                "connections.ruleDialog.sourceHint",
                "Matches all requests from this IP or subnet, including requests from other applications. No port filtering.",
            )),
            Kind::Destination => Some(tr(
                "connections.ruleDialog.destinationHint",
                "Matches this destination IP or subnet across all domains. No port filtering.",
            )),
            Kind::Process if self.targets.process.as_ref().is_some_and(|p| p.kind == "PROCESS-PATH") => Some(tr(
                "connections.ruleDialog.processPathHint",
                "Matches all destinations accessed by processes at this path.",
            )),
            Kind::Process => Some(tr(
                "connections.ruleDialog.processNameHint",
                "Matches all destinations accessed by processes with this name.",
            )),
            Kind::Domain => None,
        };
        let destination = self.loaded.as_ref().map(|loaded| {
            let (key, fallback) = if modifying {
                (
                    "connections.ruleDialog.editDestination",
                    "Update the existing rule in “{{name}}”, keeping its position.",
                )
            } else {
                (
                    "connections.ruleDialog.destination",
                    "Add to the prepend rules of “{{name}}”.",
                )
            };
            format_name(tr(key, fallback), "name", &loaded.destination.profile_name)
        });
        let rule_mode_hint = self.loaded.as_ref().is_some_and(|loaded| !loaded.rule_mode);
        let can_save = self.can_save(&draft);
        let save_label = if modifying {
            tr("connections.ruleDialog.saveAndApply", "Save and apply")
        } else {
            tr("connections.ruleDialog.addAndApply", "Add and apply")
        };
        let theme = cx.theme();
        let (border, background, foreground) = (theme.border, theme.background, theme.foreground);

        div()
            .size_full()
            .min_w(px(600.))
            .min_h(px(500.))
            .flex()
            .flex_col()
            .text_size(px(13.))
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
                            .tooltip(tr("shared.actions.cancel", "Cancel"))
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
                                el.child(
                                    div()
                                        .p_3()
                                        .rounded(px(8.))
                                        .border_1()
                                        .border_color(border)
                                        .bg(cx.theme().muted)
                                        .child(tr(
                                            "connections.ruleDialog.ruleModeHint",
                                            "Rule-based routing takes effect in Rule mode.",
                                        )),
                                )
                            })
                            .when_some(self.error.clone(), |el, error| el.child(self.render_error(&error, cx)))
                            .child(
                                column()
                                    .gap_0p5()
                                    .when_some(destination, |el, text| el.child(muted(text, cx)))
                                    .child(muted(
                                        tr(
                                            "connections.ruleDialog.newConnections",
                                            "New connections will match the updated configuration.",
                                        ),
                                        cx,
                                    )),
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
                        button("quick-rule-cancel", tr("shared.actions.cancel", "Cancel"))
                            .ghost()
                            .disabled(self.saving)
                            .on_click(cx.listener(|this, _, _, cx| this.dismiss(cx))),
                    )
                    .child(
                        button("quick-rule-save", save_label)
                            .primary()
                            .loading(self.saving)
                            .disabled(!can_save)
                            .on_click(cx.listener(|this, _, _, cx| this.submit(cx))),
                    ),
            )
    }
}
