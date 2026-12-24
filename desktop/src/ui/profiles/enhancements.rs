mod groups;
mod rows;

use phoenix_subscription::share_links;

use self::groups::{GroupForm, render_groups_builder};
use self::rows::render_sequence_list_panel;
use crate::config::rules::{RuleEdit, RuleMetadata};
use crate::ui::search::{Filter, Search};
use std::collections::HashSet;

use gpui::{
    Anchor, AppContext as _, Context, Div, Entity, FocusHandle, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, Subscription, UniformListScrollHandle, Window,
    div, px,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::{Editor, EditorState, Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_component::scroll::ScrollableElement as _;
use gpui_component::spinner::Spinner;
use gpui_component::switch::Switch;
use gpui_component::{ActiveTheme as _, Disableable as _, IconName, Sizable as _};
use serde::{Deserialize, Serialize};
use serde_yaml_ng::Value;

use super::actions::notify_saved;
use super::dialogs;
use super::format::{describe_failure, validate_ip_cidr, validate_network, validate_port, validate_positive_integer};
use super::{ActiveView, ProfilesPage};
use crate::cmd;
use crate::config::Config;
use crate::core::validate::ValidationOutcome;
use crate::ui::kit::{self, tr};
use gpui::prelude::FluentBuilder as _;

const BUILTIN_POLICIES: [&str; 4] = ["DIRECT", "REJECT", "REJECT-DROP", "PASS"];
const SUB_RULE: &str = "SUB-RULE";

#[derive(Clone, Copy)]
struct RuleTypeSpec {
    name: &'static str,
    requires_condition: bool,
    supports_no_resolve: bool,
    example: &'static str,
    validator: RuleValidator,
}

#[derive(Clone, Copy)]
enum RuleValidator {
    None,
    Port,
    IpCidr,
    PositiveInt,
    Network,
}

const RULE_TYPES: [RuleTypeSpec; 33] = [
    RuleTypeSpec {
        name: "DOMAIN",
        requires_condition: true,
        supports_no_resolve: false,
        example: "example.com",
        validator: RuleValidator::None,
    },
    RuleTypeSpec {
        name: "DOMAIN-SUFFIX",
        requires_condition: true,
        supports_no_resolve: false,
        example: "example.com",
        validator: RuleValidator::None,
    },
    RuleTypeSpec {
        name: "DOMAIN-KEYWORD",
        requires_condition: true,
        supports_no_resolve: false,
        example: "example",
        validator: RuleValidator::None,
    },
    RuleTypeSpec {
        name: "DOMAIN-REGEX",
        requires_condition: true,
        supports_no_resolve: false,
        example: "example.*",
        validator: RuleValidator::None,
    },
    RuleTypeSpec {
        name: "GEOSITE",
        requires_condition: true,
        supports_no_resolve: false,
        example: "youtube",
        validator: RuleValidator::None,
    },
    RuleTypeSpec {
        name: "GEOIP",
        requires_condition: true,
        supports_no_resolve: true,
        example: "CN",
        validator: RuleValidator::None,
    },
    RuleTypeSpec {
        name: "SRC-GEOIP",
        requires_condition: true,
        supports_no_resolve: false,
        example: "CN",
        validator: RuleValidator::None,
    },
    RuleTypeSpec {
        name: "IP-ASN",
        requires_condition: true,
        supports_no_resolve: true,
        example: "13335",
        validator: RuleValidator::PositiveInt,
    },
    RuleTypeSpec {
        name: "SRC-IP-ASN",
        requires_condition: true,
        supports_no_resolve: false,
        example: "9808",
        validator: RuleValidator::PositiveInt,
    },
    RuleTypeSpec {
        name: "IP-CIDR",
        requires_condition: true,
        supports_no_resolve: true,
        example: "127.0.0.0/8",
        validator: RuleValidator::IpCidr,
    },
    RuleTypeSpec {
        name: "IP-CIDR6",
        requires_condition: true,
        supports_no_resolve: true,
        example: "2620:0:2d0:200::7/32",
        validator: RuleValidator::IpCidr,
    },
    RuleTypeSpec {
        name: "SRC-IP-CIDR",
        requires_condition: true,
        supports_no_resolve: false,
        example: "192.168.1.1/32",
        validator: RuleValidator::IpCidr,
    },
    RuleTypeSpec {
        name: "IP-SUFFIX",
        requires_condition: true,
        supports_no_resolve: true,
        example: "8.8.8.8/24",
        validator: RuleValidator::IpCidr,
    },
    RuleTypeSpec {
        name: "SRC-IP-SUFFIX",
        requires_condition: true,
        supports_no_resolve: false,
        example: "192.168.1.1/24",
        validator: RuleValidator::IpCidr,
    },
    RuleTypeSpec {
        name: "SRC-PORT",
        requires_condition: true,
        supports_no_resolve: false,
        example: "7777",
        validator: RuleValidator::Port,
    },
    RuleTypeSpec {
        name: "DST-PORT",
        requires_condition: true,
        supports_no_resolve: false,
        example: "443",
        validator: RuleValidator::Port,
    },
    RuleTypeSpec {
        name: "IN-PORT",
        requires_condition: true,
        supports_no_resolve: false,
        example: "7897",
        validator: RuleValidator::Port,
    },
    RuleTypeSpec {
        name: "DSCP",
        requires_condition: true,
        supports_no_resolve: false,
        example: "4",
        validator: RuleValidator::None,
    },
    RuleTypeSpec {
        name: "PROCESS-NAME",
        requires_condition: true,
        supports_no_resolve: false,
        example: "chrome.exe",
        validator: RuleValidator::None,
    },
    RuleTypeSpec {
        name: "PROCESS-PATH",
        requires_condition: true,
        supports_no_resolve: false,
        example: "/usr/bin/curl",
        validator: RuleValidator::None,
    },
    RuleTypeSpec {
        name: "PROCESS-NAME-REGEX",
        requires_condition: true,
        supports_no_resolve: false,
        example: ".*telegram.*",
        validator: RuleValidator::None,
    },
    RuleTypeSpec {
        name: "PROCESS-PATH-REGEX",
        requires_condition: true,
        supports_no_resolve: false,
        example: ".*bin/wget",
        validator: RuleValidator::None,
    },
    RuleTypeSpec {
        name: "NETWORK",
        requires_condition: true,
        supports_no_resolve: false,
        example: "udp",
        validator: RuleValidator::Network,
    },
    RuleTypeSpec {
        name: "UID",
        requires_condition: true,
        supports_no_resolve: false,
        example: "1001",
        validator: RuleValidator::PositiveInt,
    },
    RuleTypeSpec {
        name: "IN-TYPE",
        requires_condition: true,
        supports_no_resolve: false,
        example: "SOCKS/HTTP",
        validator: RuleValidator::None,
    },
    RuleTypeSpec {
        name: "IN-USER",
        requires_condition: true,
        supports_no_resolve: false,
        example: "mihomo",
        validator: RuleValidator::None,
    },
    RuleTypeSpec {
        name: "IN-NAME",
        requires_condition: true,
        supports_no_resolve: false,
        example: "ss",
        validator: RuleValidator::None,
    },
    RuleTypeSpec {
        name: "RULE-SET",
        requires_condition: true,
        supports_no_resolve: true,
        example: "providername",
        validator: RuleValidator::None,
    },
    RuleTypeSpec {
        name: SUB_RULE,
        requires_condition: true,
        supports_no_resolve: false,
        example: "(NETWORK,tcp)",
        validator: RuleValidator::None,
    },
    RuleTypeSpec {
        name: "AND",
        requires_condition: true,
        supports_no_resolve: false,
        example: "((DOMAIN,a.com),(NETWORK,UDP))",
        validator: RuleValidator::None,
    },
    RuleTypeSpec {
        name: "OR",
        requires_condition: true,
        supports_no_resolve: false,
        example: "((NETWORK,UDP),(DOMAIN,a.com))",
        validator: RuleValidator::None,
    },
    RuleTypeSpec {
        name: "NOT",
        requires_condition: true,
        supports_no_resolve: false,
        example: "((DOMAIN,a.com))",
        validator: RuleValidator::None,
    },
    RuleTypeSpec {
        name: "MATCH",
        requires_condition: false,
        supports_no_resolve: false,
        example: "",
        validator: RuleValidator::None,
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SequenceKind {
    Rules,
    Proxies,
    Groups,
}

impl SequenceKind {
    pub(super) fn title(self) -> String {
        match self {
            Self::Rules => tr("rules.modals.editor.title", "Edit Rules"),
            Self::Proxies => tr("profiles.modals.proxiesEditor.title", "Edit Proxies"),
            Self::Groups => tr("profiles.modals.groupsEditor.title", "Edit Proxy Groups"),
        }
    }
}

/// A list that is present but empty, such as `prepend:`, reads as null.
#[derive(Default, Deserialize)]
#[serde(default)]
struct RawSequenceYaml {
    prepend: Option<Vec<Value>>,
    append: Option<Vec<Value>>,
    delete: Option<Vec<Value>>,
    #[serde(flatten)]
    extra: serde_yaml_ng::Mapping,
}

#[derive(Debug, Clone)]
pub(super) struct SequenceTarget {
    pub(super) kind: SequenceKind,
    pub(super) profile_uid: String,
    pub(super) companion_uid: String,
    pub(super) groups_uid: Option<String>,
    pub(super) proxies_uid: Option<String>,
    pub(super) merge_uid: Option<String>,
}

struct SequenceLoadBundle {
    raw_yaml: String,
    parsed: Result<SequenceParts, String>,
    original_items: Vec<Value>,
    base_policies: Vec<String>,
    rule_set_options: Vec<String>,
    sub_rule_options: Vec<String>,
    provider_options: Vec<String>,
    interfaces: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SequenceTab {
    Builder,
    List,
}

pub(super) struct SequenceEditorState {
    pub(super) session_id: u64,
    pub(super) target: SequenceTarget,
    pub(super) visual_mode: bool,
    compact_tab: SequenceTab,
    pub(super) loading: bool,
    /// False until the file was read. Saving before that would replace it with an empty draft.
    loaded: bool,
    pub(super) saving: bool,
    pub(super) dirty: bool,
    pub(super) saved_yaml: String,
    saved_parts: Option<SequenceParts>,
    pub(super) pending_editor_text: Option<String>,
    pub(super) error_banner: Option<String>,
    pub(super) confirm_discard: bool,
    pub(super) yaml_editor: Entity<EditorState>,
    search: Entity<Search>,
    filter: Filter,
    pub(super) prepend: Vec<Value>,
    pub(super) append: Vec<Value>,
    pub(super) delete: Vec<String>,
    pub(super) delete_set: HashSet<String>,
    metadata: RuleMetadata,
    extra: serde_yaml_ng::Mapping,
    disabled_set: HashSet<String>,
    note_rule: Option<String>,
    note_input: Entity<InputState>,
    pub(super) original_items: Vec<Value>,
    visible_rows: Vec<rows::Row>,
    list_focus: FocusHandle,
    list_scroll: UniformListScrollHandle,
    /// The row that keyboard commands act on, as an index into `visible_rows`.
    cursor: Option<usize>,
    /// Names from the other profile files. Group editing adds its own entries to these.
    base_policies: Vec<String>,
    pub(super) policy_options: Vec<String>,
    pub(super) rule_set_options: Vec<String>,
    sub_rule_options: Vec<String>,
    pub(super) provider_options: Vec<String>,
    interfaces: Vec<String>,
    // Rules form state
    pub(super) rule_type_idx: usize,
    pub(super) rule_content_input: Entity<InputState>,
    pub(super) rule_policy: String,
    rule_sub_rule: String,
    pub(super) rule_no_resolve: bool,
    // Proxies form state
    pub(super) proxy_yaml_input: Entity<TextareaState>,
    group: GroupForm,
    pub(super) _subscriptions: Vec<Subscription>,
}

impl SequenceEditorState {
    pub(super) fn sync_pending(&mut self, window: &mut Window, cx: &mut Context<ProfilesPage>) {
        if let Some(text) = self.pending_editor_text.take() {
            self.yaml_editor
                .update(cx, |state, cx| state.set_value(text, window, cx));
        }
    }

    fn serialize_visual_yaml(&self) -> anyhow::Result<String> {
        serialize_sequence(&self.prepend, &self.append, &self.delete, &self.metadata, &self.extra)
    }

    fn recompute_visual_dirty(&mut self) {
        self.dirty = match &self.saved_parts {
            Some(saved) => {
                self.prepend != saved.prepend
                    || self.append != saved.append
                    || self.delete != saved.delete
                    || self.metadata != saved.metadata
                    || self.extra != saved.extra
            }
            None => true,
        };
    }

    /// Group options follow the visual list, so added groups are offered and deleted ones are not.
    fn rebuild_policies(&mut self) {
        let mut policies: Vec<String> = BUILTIN_POLICIES.map(str::to_owned).into();
        if self.target.kind == SequenceKind::Groups {
            let kept = self
                .original_items
                .iter()
                .filter(|item| item_name(item).is_some_and(|name| !self.delete_set.contains(name)));
            let groups = self.prepend.iter().chain(kept).chain(&self.append);
            policies.extend(groups.filter_map(item_name).map(str::to_owned));
        }
        policies.extend(self.base_policies.iter().cloned());
        let mut seen = HashSet::new();
        policies.retain(|name| seen.insert(name.clone()));
        self.group.rebuild_matches(&policies);
        self.policy_options = policies;
    }

    fn apply_parts(&mut self, parts: SequenceParts) {
        self.delete_set = parts.delete.iter().cloned().collect();
        self.disabled_set = parts
            .metadata
            .disabled
            .iter()
            .map(|rule| rule.trim().to_owned())
            .collect();
        self.prepend = parts.prepend;
        self.append = parts.append;
        self.delete = parts.delete;
        self.metadata = parts.metadata;
        self.extra = parts.extra;
        self.note_rule = None;
        self.rebuild_visible_rows();
        self.rebuild_policies();
    }

    fn mark_visual_changed(&mut self) {
        self.rebuild_visible_rows();
        if self.target.kind == SequenceKind::Groups {
            self.rebuild_policies();
        }
        self.recompute_visual_dirty();
        self.confirm_discard = false;
        self.error_banner = None;
    }

    fn edit_rule(&mut self, rule: &str, edit: RuleEdit) {
        if self.saving {
            return;
        }
        if let RuleEdit::Enabled(enabled) = &edit {
            if *enabled {
                self.disabled_set.remove(rule.trim());
            } else {
                self.disabled_set.insert(rule.trim().to_owned());
            }
        }
        self.metadata.edit(rule, edit);
        if !matches!(self.filter, Filter::All) {
            self.rebuild_visible_rows();
        }
        self.recompute_visual_dirty();
        self.confirm_discard = false;
        self.error_banner = None;
    }
}

fn serialize_sequence(
    prepend: &[Value],
    append: &[Value],
    delete: &[String],
    metadata: &RuleMetadata,
    extra: &serde_yaml_ng::Mapping,
) -> anyhow::Result<String> {
    #[derive(Serialize)]
    struct Output<'a> {
        prepend: &'a [Value],
        append: &'a [Value],
        delete: &'a [String],
        #[serde(flatten)]
        metadata: &'a RuleMetadata,
        #[serde(flatten)]
        extra: &'a serde_yaml_ng::Mapping,
    }
    Ok(serde_yaml_ng::to_string(&Output {
        prepend,
        append,
        delete,
        metadata,
        extra,
    })?)
}

fn normalize_delete_values(values: Vec<Value>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for val in values {
        let name = match val {
            Value::String(s) => Some(s),
            Value::Mapping(map) => map
                .get(Value::String("name".to_owned()))
                .and_then(Value::as_str)
                .map(str::to_owned),
            _ => None,
        };
        if let Some(name) = name
            && !name.is_empty()
            && seen.insert(name.clone())
        {
            out.push(name);
        }
    }
    out
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct SequenceParts {
    prepend: Vec<Value>,
    append: Vec<Value>,
    delete: Vec<String>,
    metadata: RuleMetadata,
    extra: serde_yaml_ng::Mapping,
}

fn parse_sequence_yaml(raw: &str) -> Result<SequenceParts, String> {
    let describe = |err: serde_yaml_ng::Error| {
        tr(
            "profiles.modals.sequenceEditor.errors.invalidYaml",
            "This is not valid YAML: {{message}}",
        )
        .replace("{{message}}", &err.to_string())
    };
    if raw.trim().is_empty() {
        return Ok(SequenceParts::default());
    }
    let mut parsed = match serde_yaml_ng::from_str::<Value>(raw).map_err(describe)? {
        Value::Null => RawSequenceYaml::default(),
        document => serde_yaml_ng::from_value(document).map_err(describe)?,
    };
    let items = |list: Option<Vec<Value>>| list.into_iter().flatten().filter(|item| !item.is_null()).collect();
    Ok(SequenceParts {
        prepend: items(parsed.prepend),
        append: items(parsed.append),
        delete: normalize_delete_values(parsed.delete.unwrap_or_default()),
        metadata: RuleMetadata::take(&mut parsed.extra).map_err(|err| err.to_string())?,
        extra: parsed.extra,
    })
}

fn item_name(value: &Value) -> Option<&str> {
    value
        .get("name")
        .and_then(Value::as_str)
        .or_else(|| value.as_str())
        .filter(|name| !name.is_empty())
}

fn policy_label(name: &str) -> String {
    if BUILTIN_POLICIES.contains(&name) {
        tr(&format!("proxies.components.enums.policies.{name}"), name)
    } else {
        name.to_owned()
    }
}

/// Names left in a profile list after a companion file changed it.
fn merged_names(original: &[Value], companion: &Value) -> Vec<String> {
    let deleted: HashSet<String> = normalize_delete_values(mapping_seq(companion, "delete"))
        .into_iter()
        .collect();
    let prepend = mapping_seq(companion, "prepend");
    let append = mapping_seq(companion, "append");
    let kept = original
        .iter()
        .filter(|item| item_name(item).is_some_and(|name| !deleted.contains(name)));
    prepend
        .iter()
        .chain(kept)
        .chain(&append)
        .filter_map(item_name)
        .map(str::to_owned)
        .collect()
}

fn item_key(kind: SequenceKind, value: &Value) -> String {
    match kind {
        SequenceKind::Rules => value.as_str().map_or_else(
            || serde_yaml_ng::to_string(value).unwrap_or_default().trim().to_owned(),
            str::to_owned,
        ),
        SequenceKind::Proxies | SequenceKind::Groups => item_name(value).unwrap_or("(unnamed)").to_owned(),
    }
}

fn mapping_seq(doc: &Value, key: &str) -> Vec<Value> {
    doc.as_mapping()
        .and_then(|m| m.get(Value::String(key.to_owned())))
        .and_then(Value::as_sequence)
        .cloned()
        .unwrap_or_default()
}

fn mapping_keys(doc: &Value, key: &str) -> Vec<String> {
    doc.as_mapping()
        .and_then(|m| m.get(Value::String(key.to_owned())))
        .and_then(Value::as_mapping)
        .map_or_default(|sub| sub.keys().filter_map(Value::as_str).map(str::to_owned).collect())
}

async fn read_optional_yaml(uid: Option<&str>) -> Value {
    let Some(uid) = uid.filter(|u| !u.is_empty()) else {
        return Value::Null;
    };
    let Ok(text) = cmd::read_profile_file(uid.to_owned()).await else {
        return Value::Null;
    };
    serde_yaml_ng::from_str::<Value>(&text).unwrap_or(Value::Null)
}

async fn load_sequence_bundle(target: SequenceTarget) -> anyhow::Result<SequenceLoadBundle> {
    let raw_yaml = cmd::read_profile_file(target.companion_uid.clone()).await?;
    let parsed = parse_sequence_yaml(&raw_yaml);
    let verge = Config::verge().await.latest_arc();

    let (profile_doc, groups_doc, proxies_doc, merge_doc, global_merge_doc) = tokio::join!(
        read_optional_yaml(Some(target.profile_uid.as_str())),
        read_optional_yaml(target.groups_uid.as_deref()),
        read_optional_yaml(target.proxies_uid.as_deref()),
        read_optional_yaml(target.merge_uid.as_deref().filter(|uid| verge.applies_extension(uid))),
        read_optional_yaml(Some("Merge").filter(|uid| verge.applies_extension(uid))),
    );

    let original_items = match target.kind {
        SequenceKind::Rules => mapping_seq(&profile_doc, "rules"),
        SequenceKind::Proxies => mapping_seq(&profile_doc, "proxies"),
        SequenceKind::Groups => mapping_seq(&profile_doc, "proxy-groups"),
    };

    // Groups are derived from the list being edited, so only their possible members are read here.
    let base_policies = match target.kind {
        SequenceKind::Rules => merged_names(&mapping_seq(&profile_doc, "proxy-groups"), &groups_doc),
        SequenceKind::Groups => merged_names(&mapping_seq(&profile_doc, "proxies"), &proxies_doc),
        SequenceKind::Proxies => Vec::new(),
    };
    let defined = |key: &str| {
        let mut names: Vec<String> = Vec::new();
        for name in [&profile_doc, &merge_doc, &global_merge_doc]
            .into_iter()
            .flat_map(|document| mapping_keys(document, key))
        {
            if !names.contains(&name) {
                names.push(name);
            }
        }
        names
    };
    let interfaces = if target.kind == SequenceKind::Groups {
        tokio::task::spawn_blocking(cmd::get_network_interfaces).await?
    } else {
        Vec::new()
    };

    Ok(SequenceLoadBundle {
        raw_yaml,
        parsed,
        original_items,
        base_policies,
        rule_set_options: defined("rule-providers"),
        sub_rule_options: defined("sub-rules"),
        provider_options: defined("proxy-providers"),
        interfaces,
    })
}

impl ProfilesPage {
    pub(super) fn open_sequence_editor(&mut self, target: SequenceTarget, window: &mut Window, cx: &mut Context<Self>) {
        self.editor_session_seq = self.editor_session_seq.wrapping_add(1);
        let session_id = self.editor_session_seq;

        let yaml_editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("yaml")
                .line_number(true)
                .searchable(true)
                .soft_wrap(false)
        });
        let search = cx.new(|cx| Search::new(window, cx));
        let rule_content_input = cx.new(|cx| InputState::new(window, cx).placeholder(RULE_TYPES[0].example));
        let proxy_yaml_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(tr(
                    "profiles.modals.proxiesEditor.placeholders.linksOrYaml",
                    "Share links, one per line or Base64 encoded, or Mihomo YAML",
                ))
                .auto_grow(6, 12)
        });
        let (group, mut subscriptions) = GroupForm::new(window, cx);

        let sub_yaml = cx.subscribe_in(&yaml_editor, window, |this, state, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change)
                && let ActiveView::SequenceEditor(seq) = &mut this.active_view
                && !seq.visual_mode
            {
                let current = state.read(cx).value();
                seq.dirty = current.as_ref() != seq.saved_yaml;
                seq.confirm_discard = false;
                cx.notify();
            }
        });
        let sub_filter = cx.subscribe(&search, |this, _, filter: &Filter, cx| {
            if let ActiveView::SequenceEditor(seq) = &mut this.active_view {
                seq.filter = filter.clone();
                seq.rebuild_visible_rows();
                cx.notify();
            }
        });
        let sub_rule_enter = cx.subscribe_in(
            &rule_content_input,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.add_rule_entry(true, window, cx);
                }
            },
        );
        let note_input = cx.new(|cx| InputState::new(window, cx).placeholder(tr("rules.page.note", "Rule note")));
        let sub_note = cx.subscribe(&note_input, |this, input, event: &InputEvent, cx| {
            if let ActiveView::SequenceEditor(seq) = &mut this.active_view
                && let Some(rule) = seq.note_rule.clone()
            {
                match event {
                    InputEvent::Change => seq.edit_rule(&rule, RuleEdit::Note(input.read(cx).value().to_string())),
                    InputEvent::PressEnter { .. } => seq.note_rule = None,
                    _ => return,
                }
                cx.notify();
            }
        });
        subscriptions.extend([sub_yaml, sub_filter, sub_rule_enter, sub_note]);

        self.active_view = ActiveView::SequenceEditor(Box::new(SequenceEditorState {
            session_id,
            target: target.clone(),
            visual_mode: true,
            compact_tab: SequenceTab::List,
            loading: true,
            loaded: false,
            saving: false,
            dirty: false,
            saved_yaml: String::new(),
            saved_parts: None,
            pending_editor_text: None,
            error_banner: None,
            confirm_discard: false,
            yaml_editor,
            search,
            filter: Filter::All,
            prepend: Vec::new(),
            append: Vec::new(),
            delete: Vec::new(),
            delete_set: HashSet::new(),
            metadata: RuleMetadata::default(),
            extra: serde_yaml_ng::Mapping::new(),
            disabled_set: HashSet::new(),
            note_rule: None,
            note_input,
            original_items: Vec::new(),
            visible_rows: Vec::new(),
            // A tracked handle carries its own tab stop; the element setting does not reach it.
            list_focus: cx.focus_handle().tab_stop(true),
            list_scroll: UniformListScrollHandle::new(),
            cursor: None,
            base_policies: Vec::new(),
            policy_options: Vec::new(),
            rule_set_options: Vec::new(),
            sub_rule_options: Vec::new(),
            provider_options: Vec::new(),
            interfaces: Vec::new(),
            rule_type_idx: 0,
            rule_content_input,
            rule_policy: BUILTIN_POLICIES[0].to_owned(),
            rule_sub_rule: String::new(),
            rule_no_resolve: false,
            proxy_yaml_input,
            group,
            _subscriptions: subscriptions,
        }));
        cx.notify();

        self.load_sequence_editor_data(session_id, target, cx);
    }

    pub(super) fn reload_sequence_editor(&mut self, cx: &mut Context<Self>) {
        let (session_id, target) = match &mut self.active_view {
            ActiveView::SequenceEditor(seq) if !seq.saving => {
                seq.loading = true;
                seq.error_banner = None;
                seq.confirm_discard = false;
                (seq.session_id, seq.target.clone())
            }
            _ => return,
        };
        cx.notify();
        self.load_sequence_editor_data(session_id, target, cx);
    }

    fn load_sequence_editor_data(&self, session_id: u64, target: SequenceTarget, cx: &Context<Self>) {
        kit::run(
            cx,
            async move { load_sequence_bundle(target).await },
            move |this, result, _cx| {
                let ActiveView::SequenceEditor(seq) = &mut this.active_view else {
                    return;
                };
                if seq.session_id != session_id {
                    return;
                }
                seq.loading = false;
                match result {
                    Ok(bundle) => {
                        seq.loaded = true;
                        seq.saved_yaml.clone_from(&bundle.raw_yaml);
                        seq.pending_editor_text = Some(bundle.raw_yaml);
                        seq.original_items = bundle.original_items;
                        seq.base_policies = bundle.base_policies;
                        seq.rule_set_options = bundle.rule_set_options;
                        seq.rule_sub_rule = bundle.sub_rule_options.first().cloned().unwrap_or_default();
                        seq.sub_rule_options = bundle.sub_rule_options;
                        seq.provider_options = bundle.provider_options;
                        seq.interfaces = bundle.interfaces;
                        seq.dirty = false;
                        // A file the visual editor cannot read opens as text, with the reason shown.
                        let (parts, error) = match bundle.parsed {
                            Ok(parts) => (Some(parts), None),
                            Err(error) => (None, Some(error)),
                        };
                        seq.visual_mode = parts.is_some();
                        seq.error_banner = error;
                        seq.saved_parts.clone_from(&parts);
                        seq.apply_parts(parts.unwrap_or_default());
                    }
                    Err(err) => seq.error_banner = Some(describe_failure(&err)),
                }
            },
        );
    }

    pub(super) fn toggle_sequence_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ActiveView::SequenceEditor(seq) = &mut self.active_view else {
            return;
        };
        if !seq.loaded || seq.loading || seq.saving {
            return;
        }
        if seq.visual_mode {
            seq.note_rule = None;
            match seq.serialize_visual_yaml() {
                Ok(yaml) => {
                    seq.yaml_editor.update(cx, |ed, cx| ed.set_value(yaml, window, cx));
                    seq.visual_mode = false;
                    seq.error_banner = None;
                }
                Err(err) => {
                    seq.error_banner = Some(err.to_string());
                }
            }
        } else {
            let raw = seq.yaml_editor.read(cx).value().to_string();
            match parse_sequence_yaml(&raw) {
                Ok(parts) => {
                    seq.apply_parts(parts);
                    seq.visual_mode = true;
                    seq.recompute_visual_dirty();
                    seq.error_banner = None;
                }
                Err(err) => {
                    seq.error_banner = Some(err);
                }
            }
        }
        cx.notify();
    }

    pub(super) fn save_sequence_editor(&mut self, cx: &mut Context<Self>) {
        let (session_id, companion_uid, original, yaml_content) = match &mut self.active_view {
            ActiveView::SequenceEditor(seq) if seq.loaded && !seq.loading && !seq.saving && seq.dirty => {
                let yaml = if seq.visual_mode {
                    match seq.serialize_visual_yaml() {
                        Ok(text) => text,
                        Err(err) => {
                            seq.error_banner = Some(err.to_string());
                            cx.notify();
                            return;
                        }
                    }
                } else {
                    seq.yaml_editor.read(cx).value().to_string()
                };
                seq.saving = true;
                seq.error_banner = None;
                seq.confirm_discard = false;
                (
                    seq.session_id,
                    seq.target.companion_uid.clone(),
                    seq.saved_yaml.clone(),
                    yaml,
                )
            }
            _ => return,
        };
        cx.notify();

        let saved_copy = yaml_content.clone();
        let changed = tr(
            "profiles.modals.editor.changedElsewhere",
            "This was changed somewhere else after you opened it. Reopen the editor to continue from the new version.",
        );
        kit::run(
            cx,
            async move {
                let outcome = cmd::save_edited_profile_file(companion_uid, yaml_content, &original, changed).await?;
                let discarded = if outcome.is_valid() {
                    cmd::take_discarded_keys_notice()
                } else {
                    None
                };
                Ok((outcome, discarded))
            },
            move |this, result, cx| {
                let mut saved_ok = false;
                if let ActiveView::SequenceEditor(seq) = &mut this.active_view
                    && seq.session_id == session_id
                {
                    seq.saving = false;
                    match &result {
                        Ok((ValidationOutcome::Valid, _)) => {
                            seq.saved_parts = parse_sequence_yaml(&saved_copy).ok();
                            seq.saved_yaml = saved_copy;
                            seq.dirty = false;
                            seq.error_banner = None;
                            seq.confirm_discard = false;
                            saved_ok = true;
                        }
                        Ok((outcome, _)) => {
                            seq.error_banner = Some(outcome.to_string());
                        }
                        Err(err) => {
                            seq.error_banner = Some(describe_failure(err));
                        }
                    }
                }
                // The editor cannot close while saving, so its banner reports any failure.
                if let Ok((ValidationOutcome::Valid, discarded)) = result {
                    if saved_ok {
                        this.force_close_editor(cx);
                    }
                    notify_saved(discarded);
                    this.refresh(cx);
                }
            },
        );
    }

    pub(super) fn request_close_sequence_editor(&mut self, cx: &mut Context<Self>) {
        if let ActiveView::SequenceEditor(seq) = &mut self.active_view {
            if seq.saving {
                return;
            }
            if seq.dirty {
                seq.confirm_discard = true;
                cx.notify();
                return;
            }
        }
        self.active_view = ActiveView::List;
        cx.notify();
    }

    fn add_rule_entry(&mut self, prepend: bool, window: &mut Window, cx: &mut Context<Self>) {
        let ActiveView::SequenceEditor(seq) = &mut self.active_view else {
            return;
        };
        if seq.saving {
            return;
        }
        let spec = RULE_TYPES.get(seq.rule_type_idx).copied().unwrap_or(RULE_TYPES[0]);
        let content = seq.rule_content_input.read(cx).value().trim().to_owned();

        if spec.requires_condition && content.is_empty() {
            seq.error_banner = Some(tr(
                "rules.modals.editor.form.validation.conditionRequired",
                "Rule Condition Required",
            ));
            cx.notify();
            return;
        }
        let valid = match spec.validator {
            RuleValidator::None => true,
            RuleValidator::Port => validate_port(&content),
            RuleValidator::IpCidr => validate_ip_cidr(&content),
            RuleValidator::PositiveInt => validate_positive_integer(&content),
            RuleValidator::Network => validate_network(&content),
        };
        // A sub-rule sends the match to a named rule list instead of a policy.
        let policy = if spec.name == SUB_RULE {
            &seq.rule_sub_rule
        } else {
            &seq.rule_policy
        };
        if (spec.requires_condition && !valid) || policy.is_empty() {
            seq.error_banner = Some(tr("rules.modals.editor.form.validation.invalidRule", "Invalid Rule"));
            cx.notify();
            return;
        }

        let mut rule = String::from(spec.name);
        if spec.requires_condition {
            rule.push(',');
            rule.push_str(&content);
        }
        rule.push(',');
        rule.push_str(policy);
        if spec.supports_no_resolve && seq.rule_no_resolve {
            rule.push_str(",no-resolve");
        }

        let val = Value::String(rule);
        let list = if prepend { &mut seq.prepend } else { &mut seq.append };
        if !list.contains(&val) {
            if prepend {
                list.insert(0, val);
            } else {
                list.push(val);
            }
        }
        seq.rule_content_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        seq.mark_visual_changed();
        cx.notify();
    }

    fn add_proxy_entries(&mut self, prepend: bool, window: &mut Window, cx: &mut Context<Self>) {
        let ActiveView::SequenceEditor(seq) = &mut self.active_view else {
            return;
        };
        if seq.saving {
            return;
        }
        let raw = seq.proxy_yaml_input.read(cx).value();
        let (proxies, failed) = match parse_proxies(&raw) {
            Ok(parsed) => parsed,
            Err(message) => {
                seq.error_banner = Some(message);
                cx.notify();
                return;
            }
        };

        // Two proxies with one name make the core reject the whole config.
        let mut added: Vec<Value> = Vec::with_capacity(proxies.len());
        let mut names = HashSet::new();
        let mut duplicates = 0;
        for proxy in proxies {
            let name = item_name(&proxy).unwrap_or_default();
            if seq.uses_name(name) || !names.insert(name.to_owned()) {
                duplicates += 1;
            } else {
                added.push(proxy);
            }
        }
        let count = added.len();
        if count > 0 {
            if prepend {
                seq.prepend.splice(..0, added);
            } else {
                seq.append.extend(added);
            }
            seq.proxy_yaml_input
                .update(cx, |area, cx| area.set_value("", window, cx));
            seq.mark_visual_changed();
        }
        if duplicates + failed > 0 {
            seq.error_banner = Some(
                tr(
                    "profiles.modals.proxiesEditor.errors.skipped",
                    "Added {{added}}. Skipped {{duplicates}} with a name already in use and {{failed}} that could not be read.",
                )
                .replace("{{added}}", &count.to_string())
                .replace("{{duplicates}}", &duplicates.to_string())
                .replace("{{failed}}", &failed.to_string()),
            );
        }
        cx.notify();
    }
}

/// Reads share links or YAML. Returns the proxies and how many links could not be read.
fn parse_proxies(raw: &str) -> Result<(Vec<Value>, usize), String> {
    let invalid = || {
        tr(
            "profiles.modals.proxiesEditor.errors.invalid",
            "Paste share links, or YAML proxies that each have a name",
        )
    };
    if let Some(links) = share_links::parse(raw) {
        return Ok((links.proxies.into_iter().map(Value::Mapping).collect(), links.failed));
    }
    let proxies = match serde_yaml_ng::from_str::<Value>(raw).map_err(|err| format!("{}: {err}", invalid()))? {
        Value::Sequence(items) => items,
        Value::Mapping(mut map) => match map.remove("proxies") {
            Some(Value::Sequence(items)) => items,
            _ => vec![Value::Mapping(map)],
        },
        _ => return Err(invalid()),
    };
    if proxies.is_empty()
        || proxies
            .iter()
            .any(|proxy| !proxy.is_mapping() || item_name(proxy).is_none())
    {
        return Err(invalid());
    }
    Ok((proxies, 0))
}

pub(super) fn render_sequence_editor(seq: &SequenceEditorState, window: &Window, cx: &Context<ProfilesPage>) -> Div {
    let theme = cx.theme();
    let mode_label = if seq.visual_mode {
        tr("shared.editorModes.advanced", "Advanced")
    } else {
        tr("shared.editorModes.visualization", "Visualization")
    };
    let locked = seq.loading || seq.saving || !seq.loaded;
    let header_extra = kit::row()
        .gap(px(8.))
        .flex_shrink_0()
        .when(seq.dirty, |row| row.child(dialogs::unsaved_badge(cx)))
        .child(
            dialogs::outline_button("seq-toggle-mode", mode_label, cx)
                .h(px(28.))
                .px(px(10.))
                .disabled(locked)
                .on_click(cx.listener(|this, _, window, cx| this.toggle_sequence_mode(window, cx))),
        );
    let header = dialogs::header_with_extra(seq.target.kind.title(), header_extra, !seq.saving, cx);
    let mut body = kit::column().gap(px(10.)).flex_1().min_h_0().px(px(16.)).py(px(12.));
    if let Some(error) = &seq.error_banner {
        let retry = (!seq.loaded).then(|| {
            dialogs::compact_icon_button(
                "seq-reload",
                "RefreshRounded",
                tr("shared.actions.retry", "Retry"),
                theme.danger,
            )
            .disabled(seq.loading)
            .on_click(cx.listener(|this, _, _, cx| this.reload_sequence_editor(cx)))
        });
        body = body.child(dialogs::error_banner(error, retry, cx));
    }
    body = body.child(if seq.loading {
        div()
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(8.))
            .border_1()
            .border_color(theme.border)
            .child(Spinner::new())
    } else if !seq.loaded {
        div().flex_1()
    } else if !seq.visual_mode {
        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .rounded(px(8.))
            .border_1()
            .border_color(theme.border)
            .overflow_hidden()
            .child(
                Editor::new(&seq.yaml_editor)
                    .bordered(false)
                    .readonly(seq.saving)
                    .size_full()
                    .text_size(px(13.5)),
            )
    } else {
        render_visual_split(seq, window, cx)
    });
    dialogs::editor_surface(cx)
        .child(header)
        .when(seq.confirm_discard, |root| root.child(dialogs::confirm_discard(cx)))
        .child(body)
        .child(
            dialogs::actions(cx)
                .child(
                    dialogs::outline_button("seq-cancel", tr("shared.actions.cancel", "Cancel"), cx)
                        .disabled(seq.saving)
                        .on_click(cx.listener(|this, _, _, cx| this.dismiss_dialog(cx))),
                )
                .child(
                    dialogs::primary_button("seq-save", tr("shared.actions.save", "Save"))
                        .loading(seq.saving)
                        .disabled(locked || !seq.dirty)
                        .on_click(cx.listener(|this, _, _, cx| this.save_sequence_editor(cx))),
                ),
        )
}

fn render_visual_split(seq: &SequenceEditorState, window: &Window, cx: &Context<ProfilesPage>) -> Div {
    let builder_panel = match seq.target.kind {
        SequenceKind::Rules => render_rules_builder(seq, cx),
        SequenceKind::Proxies => render_proxies_builder(seq, cx),
        SequenceKind::Groups => render_groups_builder(seq, cx),
    };
    let narrow = window.viewport_size().width < px(760.);
    if narrow {
        let total = seq.prepend.len() + seq.original_items.len() + seq.append.len();
        let mut tabs = dialogs::segments(cx);
        for (tab, id, label) in [
            (
                SequenceTab::List,
                "seq-tab-list",
                format!("{} ({total})", tr("shared.actions.listView", "List View")),
            ),
            (SequenceTab::Builder, "seq-tab-builder", tr("shared.actions.new", "New")),
        ] {
            tabs = tabs.child(
                dialogs::segment(id, seq.compact_tab == tab, cx)
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let ActiveView::SequenceEditor(seq) = &mut this.active_view {
                            seq.compact_tab = tab;
                            cx.notify();
                        }
                    }))
                    .child(label),
            );
        }

        let active_pane = match seq.compact_tab {
            SequenceTab::Builder => div()
                .id("seq-builder-scroll")
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_y_scrollbar()
                .child(builder_panel)
                .into_any_element(),
            SequenceTab::List => div()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(render_sequence_list_panel(seq, cx))
                .into_any_element(),
        };

        return kit::column()
            .gap(px(10.))
            .flex_1()
            .min_h_0()
            .w_full()
            .child(tabs)
            .child(active_pane);
    }

    div()
        .flex()
        .flex_1()
        .min_h_0()
        .w_full()
        .gap(px(12.))
        .child(
            div()
                .id("seq-builder-scroll")
                .min_h_0()
                .min_w_0()
                .flex_1()
                .pr(px(12.))
                .border_r_1()
                .border_color(cx.theme().border)
                .overflow_y_scrollbar()
                .child(builder_panel),
        )
        .child(
            div()
                .min_h_0()
                .min_w_0()
                .flex_1()
                .child(render_sequence_list_panel(seq, cx)),
        )
}

fn labeled_block(label: String, child: impl gpui::IntoElement, cx: &Context<ProfilesPage>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(cx.theme().muted_foreground)
                .child(label),
        )
        .child(child)
}

fn rule_type_label(name: &str) -> String {
    tr(&format!("rules.modals.editor.ruleTypes.{name}"), name)
}

fn render_rules_builder(seq: &SequenceEditorState, cx: &Context<ProfilesPage>) -> Div {
    let spec = RULE_TYPES.get(seq.rule_type_idx).copied().unwrap_or(RULE_TYPES[0]);
    let view = cx.entity().downgrade();
    let current_type_idx = seq.rule_type_idx;

    let type_picker = Button::new("rule-type-picker")
        .small()
        .outline()
        .dropdown_caret(true)
        .label(rule_type_label(spec.name))
        .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
            let mut menu = menu.scrollable(true).max_h(px(300.));
            for (idx, item) in RULE_TYPES.iter().enumerate() {
                let view = view.clone();
                menu = menu.item(
                    PopupMenuItem::new(rule_type_label(item.name))
                        .checked(idx == current_type_idx)
                        .on_click(move |_, _, cx| {
                            let _ = view.update(cx, |this, cx| {
                                if let ActiveView::SequenceEditor(seq) = &mut this.active_view {
                                    seq.rule_type_idx = idx;
                                    seq.error_banner = None;
                                    cx.notify();
                                }
                            });
                        }),
                );
            }
            menu
        });

    let policy_view = cx.entity().downgrade();
    let sub_rule = spec.name == SUB_RULE;
    let (policies, current_policy) = if sub_rule {
        (seq.sub_rule_options.clone(), seq.rule_sub_rule.clone())
    } else {
        (seq.policy_options.clone(), seq.rule_policy.clone())
    };
    let policy_picker = Button::new("rule-policy-picker")
        .small()
        .outline()
        .dropdown_caret(true)
        .disabled(policies.is_empty())
        .label(if current_policy.is_empty() {
            tr("shared.statuses.empty", "Empty")
        } else {
            policy_label(&current_policy)
        })
        .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
            let mut menu = menu.scrollable(true).max_h(px(280.));
            for policy in &policies {
                let view = policy_view.clone();
                let target = policy.clone();
                let is_current = target == current_policy;
                menu = menu.item(PopupMenuItem::new(policy_label(&target)).checked(is_current).on_click(
                    move |_, _, cx| {
                        let _ = view.update(cx, |this, cx| {
                            if let ActiveView::SequenceEditor(seq) = &mut this.active_view {
                                if sub_rule {
                                    seq.rule_sub_rule.clone_from(&target);
                                } else {
                                    seq.rule_policy.clone_from(&target);
                                }
                                cx.notify();
                            }
                        });
                    },
                ));
            }
            menu
        });

    let mut form = div().flex().flex_col().gap_2p5().child(labeled_block(
        tr("rules.modals.editor.form.labels.type", "Rule Type"),
        type_picker,
        cx,
    ));

    if spec.requires_condition {
        form = form.child(labeled_block(
            format!(
                "{} ({})",
                tr("rules.modals.editor.form.labels.content", "Rule Content"),
                spec.example
            ),
            Input::new(&seq.rule_content_input).small(),
            cx,
        ));

        if spec.name == "RULE-SET" && !seq.rule_set_options.is_empty() {
            let mut chips = div().flex().flex_wrap().gap_1();
            for (idx, rs) in seq.rule_set_options.iter().enumerate() {
                let rs_val = rs.clone();
                chips = chips.child(
                    Button::new(("rule-set-pick", idx))
                        .xsmall()
                        .outline()
                        .label(rs.clone())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if let ActiveView::SequenceEditor(seq) = &mut this.active_view {
                                seq.rule_content_input.update(cx, |input, cx| {
                                    input.set_value(rs_val.clone(), window, cx);
                                });
                                cx.notify();
                            }
                        })),
                );
            }
            form = form.child(chips);
        }
    }

    form = form.child(labeled_block(
        tr("rules.modals.editor.form.labels.proxyPolicy", "Proxy Policy"),
        policy_picker,
        cx,
    ));

    if spec.supports_no_resolve {
        form = form.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .py_0p5()
                .child(
                    div()
                        .text_size(px(13.))
                        .child(tr("rules.modals.editor.form.toggles.noResolve", "No Resolve")),
                )
                .child(
                    Switch::new("rule-no-resolve")
                        .small()
                        .checked(seq.rule_no_resolve)
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            if let ActiveView::SequenceEditor(seq) = &mut this.active_view {
                                seq.rule_no_resolve = *checked;
                                cx.notify();
                            }
                        })),
                ),
        );
    }

    form.child(
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .pt_1()
            .child(
                kit::button(
                    "rule-prepend-btn",
                    tr("rules.modals.editor.form.actions.prependRule", "Prepend Rule"),
                )
                .primary()
                .icon(IconName::ArrowUp)
                .on_click(cx.listener(|this, _, window, cx| this.add_rule_entry(true, window, cx))),
            )
            .child(
                kit::button(
                    "rule-append-btn",
                    tr("rules.modals.editor.form.actions.appendRule", "Append Rule"),
                )
                .outline()
                .icon(IconName::ArrowDown)
                .on_click(cx.listener(|this, _, window, cx| this.add_rule_entry(false, window, cx))),
            ),
    )
}

fn render_proxies_builder(seq: &SequenceEditorState, cx: &Context<ProfilesPage>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_2p5()
        .child(labeled_block(
            tr("profiles.modals.proxiesEditor.fields.proxies", "Share links or YAML"),
            Textarea::new(&seq.proxy_yaml_input).small().h(px(220.)),
            cx,
        ))
        .child(
            div()
                .text_size(px(12.))
                .text_color(cx.theme().muted_foreground)
                .child(tr(
                    "profiles.modals.proxiesEditor.placeholders.multiUri",
                    "Use newlines for multiple uri(Base64 encoding supported)",
                )),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .pt_1()
                .child(
                    kit::button(
                        "proxy-prepend-btn",
                        tr("profiles.modals.proxiesEditor.actions.prepend", "Prepend Proxy"),
                    )
                    .primary()
                    .icon(IconName::ArrowUp)
                    .on_click(cx.listener(|this, _, window, cx| this.add_proxy_entries(true, window, cx))),
                )
                .child(
                    kit::button(
                        "proxy-append-btn",
                        tr("profiles.modals.proxiesEditor.actions.append", "Append Proxy"),
                    )
                    .outline()
                    .icon(IconName::ArrowDown)
                    .on_click(cx.listener(|this, _, window, cx| this.add_proxy_entries(false, window, cx))),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visual_round_trip_preserves_rule_metadata() -> Result<(), String> {
        let parts = parse_sequence_yaml(
            "prepend: ['MATCH,DIRECT']\nappend: ['MATCH,REJECT']\nnotes: {'MATCH,DIRECT': hi}\ndisabled: ['MATCH,REJECT']\nfuture: [1, 2]",
        )?;
        assert_eq!(parts.metadata.notes["MATCH,DIRECT"], "hi");
        assert_eq!(parts.metadata.disabled, ["MATCH,REJECT"]);
        let text = serialize_sequence(
            &parts.prepend,
            &parts.append,
            &parts.delete,
            &parts.metadata,
            &parts.extra,
        )
        .map_err(|err| err.to_string())?;
        assert_eq!(parts, parse_sequence_yaml(&text)?);
        Ok(())
    }

    #[test]
    fn empty_lists_and_comment_only_files_stay_editable() -> Result<(), String> {
        for raw in ["", "# nothing yet\n", "prepend:\nappend:\ndelete:\n", "prepend: []\n"] {
            assert_eq!(parse_sequence_yaml(raw)?, SequenceParts::default(), "{raw:?}");
        }
        let parts = parse_sequence_yaml("prepend: ['MATCH,DIRECT', null]\ndelete: [{name: A}, A, B]\n")?;
        assert_eq!(parts.prepend, [Value::from("MATCH,DIRECT")]);
        assert!(parts.append.is_empty());
        assert_eq!(parts.delete, ["A", "B"]);
        assert!(parse_sequence_yaml("prepend: {").is_err());
        assert!(parse_sequence_yaml("- a list").is_err());
        Ok(())
    }

    #[test]
    fn proxies_can_be_pasted_as_links_or_yaml() -> Result<(), String> {
        for raw in [
            "trojan://pw@example.com:443#A",
            "{name: A, type: direct}",
            "- {name: A, type: direct}",
            "proxies:\n  - {name: A, type: direct}\n",
        ] {
            let (proxies, failed) = parse_proxies(raw)?;
            assert_eq!(proxies.iter().filter_map(item_name).collect::<Vec<_>>(), ["A"], "{raw}");
            assert_eq!(failed, 0);
        }
        for raw in ["", "just text", "[]", "- {type: direct}", "- A"] {
            assert!(parse_proxies(raw).is_err(), "{raw}");
        }
        Ok(())
    }

    #[test]
    fn deleted_members_are_not_offered_again() -> serde_yaml_ng::Result<()> {
        let original: Vec<Value> = serde_yaml_ng::from_str("[{name: A}, {name: B}, {type: direct}]")?;
        let companion = serde_yaml_ng::from_str("{prepend: [{name: C}], append: [{name: D}], delete: [A]}")?;
        assert_eq!(merged_names(&original, &companion), ["C", "B", "D"]);
        assert_eq!(merged_names(&original, &Value::Null), ["A", "B"]);
        Ok(())
    }
}
