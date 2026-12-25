//! The form that builds one proxy group for the visual editor.
use crate::ui::locale::t;
use crate::ui::style;
use std::ops::Range;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Anchor, AppContext as _, Context, Div, Entity, InteractiveElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px, uniform_list,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_component::switch::Switch;
use gpui_component::{ActiveTheme as _, IconName, Selectable as _, Sizable as _};
use serde_yaml_ng::{Mapping, Value};

use super::super::dialogs;
use super::super::format::invalid_number;
use super::{ActiveView, ProfilesPage, SequenceEditorState, item_name, labeled_block, policy_label};
use crate::ui::kit;

const STRATEGIES: [&str; 5] = ["select", "url-test", "fallback", "load-balance", "relay"];
const EXCLUDE_TYPES: [&str; 28] = [
    "Direct",
    "Reject",
    "RejectDrop",
    "Compatible",
    "Pass",
    "Dns",
    "Shadowsocks",
    "ShadowsocksR",
    "Snell",
    "Socks5",
    "Http",
    "Vmess",
    "Vless",
    "Trojan",
    "Hysteria",
    "Hysteria2",
    "WireGuard",
    "Tuic",
    "Mieru",
    "Masque",
    "AnyTLS",
    "Sudoku",
    "Relay",
    "Selector",
    "Fallback",
    "URLTest",
    "LoadBalance",
    "Ssh",
];

struct FieldSpec {
    yaml: &'static str,
    key: &'static str,
    placeholder: &'static str,
    default: &'static str,
    number: bool,
}

impl FieldSpec {
    const fn text(yaml: &'static str, key: &'static str, placeholder: &'static str) -> Self {
        Self {
            yaml,
            key: crate::ui::locale::validate_key(key),
            placeholder,
            default: "",
            number: false,
        }
    }

    const fn number(yaml: &'static str, key: &'static str, default: &'static str) -> Self {
        Self {
            yaml,
            key: crate::ui::locale::validate_key(key),
            placeholder: default,
            default,
            number: true,
        }
    }

    fn label(&self) -> String {
        crate::ui::locale::tr_dynamic(self.key).to_string()
    }

    fn value(&self, raw: &str) -> Result<Option<Value>, String> {
        let raw = raw.trim();
        if raw.is_empty() {
            Ok(None)
        } else if self.number {
            raw.parse::<u64>()
                .map(|number| Some(number.into()))
                .map_err(|_| invalid_number(&self.label()))
        } else {
            Ok(Some(raw.into()))
        }
    }
}

const NAME: usize = 0;
const URL: usize = 1;
const INTERVAL: usize = 2;
const TIMEOUT: usize = 3;
const INTERFACE: usize = 4;
const ADVANCED_FIELDS: Range<usize> = 5..11;

const FIELDS: [FieldSpec; 11] = [
    FieldSpec::text("name", "profiles.modals.groupsEditor.fields.name", "Proxy"),
    FieldSpec::text(
        "url",
        "profiles.modals.groupsEditor.fields.healthCheckUrl",
        "http://cp.cloudflare.com/generate_204",
    ),
    FieldSpec::number("interval", "profiles.modals.groupsEditor.fields.interval", "300"),
    FieldSpec::number("timeout", "shared.labels.timeout", "5000"),
    FieldSpec::text(
        "interface-name",
        "profiles.modals.groupsEditor.fields.interfaceName",
        "",
    ),
    FieldSpec::number(
        "max-failed-times",
        "profiles.modals.groupsEditor.fields.maxFailedTimes",
        "5",
    ),
    FieldSpec::text(
        "expected-status",
        "profiles.modals.groupsEditor.fields.expectedStatus",
        "*",
    ),
    FieldSpec {
        default: "",
        ..FieldSpec::number(
            "routing-mark",
            "profiles.modals.groupsEditor.fields.routingMark",
            "6666",
        )
    },
    FieldSpec::text("icon", "profiles.modals.groupsEditor.fields.icon", "https://"),
    FieldSpec::text("filter", "profiles.modals.groupsEditor.fields.filter", "(?i)hk|tw"),
    FieldSpec::text(
        "exclude-filter",
        "profiles.modals.groupsEditor.fields.excludeFilter",
        "(?i)expire|traffic",
    ),
];

const TOGGLES: [(&str, &str); 6] = [
    (
        "include-all",
        crate::ui::locale::validate_key("profiles.modals.groupsEditor.fields.includeAll"),
    ),
    (
        "include-all-proxies",
        crate::ui::locale::validate_key("profiles.modals.groupsEditor.fields.includeAllProxies"),
    ),
    (
        "include-all-providers",
        crate::ui::locale::validate_key("profiles.modals.groupsEditor.fields.includeAllProviders"),
    ),
    (
        LAZY,
        crate::ui::locale::validate_key("profiles.modals.groupsEditor.toggles.lazy"),
    ),
    (
        "disable-udp",
        crate::ui::locale::validate_key("profiles.modals.groupsEditor.toggles.disableUdp"),
    ),
    (
        "hidden",
        crate::ui::locale::validate_key("profiles.modals.groupsEditor.toggles.hidden"),
    ),
];
const LAZY: &str = "lazy";
/// The first toggles add members on their own.
const INCLUDE_TOGGLES: usize = 3;

pub(super) struct GroupForm {
    strategy: &'static str,
    /// One input per entry in `FIELDS`.
    inputs: Vec<Entity<InputState>>,
    toggles: [bool; TOGGLES.len()],
    search: Entity<InputState>,
    query: String,
    /// Policies matching the search, as indices into the editor's options.
    matches: Vec<usize>,
    proxies: Vec<String>,
    providers: Vec<String>,
    exclude_types: Vec<&'static str>,
    advanced: bool,
}

impl GroupForm {
    pub(super) fn new(window: &mut Window, cx: &mut Context<ProfilesPage>) -> (Self, Vec<Subscription>) {
        let inputs: Vec<_> = FIELDS
            .iter()
            .map(|field| {
                cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder(field.placeholder)
                        .default_value(field.default)
                })
            })
            .collect();
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(t!("shared.placeholders.filter"))
                .clean_on_escape()
        });
        let subscriptions = vec![
            cx.subscribe_in(&inputs[NAME], window, |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.add_group_entry(true, window, cx);
                }
            }),
            cx.subscribe(&search, |this, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change)
                    && let ActiveView::SequenceEditor(seq) = &mut this.active_view
                {
                    seq.group.query = input.read(cx).value().trim().to_lowercase();
                    seq.group.rebuild_matches(&seq.policy_options);
                    cx.notify();
                }
            }),
        ];
        let form = Self {
            strategy: STRATEGIES[0],
            inputs,
            toggles: TOGGLES.map(|(yaml, ..)| yaml == LAZY),
            search,
            query: String::new(),
            matches: Vec::new(),
            proxies: Vec::new(),
            providers: Vec::new(),
            exclude_types: Vec::new(),
            advanced: false,
        };
        (form, subscriptions)
    }

    pub(super) fn rebuild_matches(&mut self, options: &[String]) {
        self.matches = options
            .iter()
            .enumerate()
            .filter(|(_, name)| self.query.is_empty() || name.to_lowercase().contains(&self.query))
            .map(|(index, _)| index)
            .collect();
    }

    fn build(&self, cx: &Context<ProfilesPage>) -> Result<(String, Value), String> {
        let name = self.inputs[NAME].read(cx).value().trim().to_owned();
        if name.is_empty() {
            return Err(t!("profiles.modals.groupsEditor.errors.nameRequired").to_string());
        }
        // The core rejects the whole config when a group has no source of members.
        if self.proxies.is_empty() && self.providers.is_empty() && !self.toggles[..INCLUDE_TOGGLES].contains(&true) {
            return Err(t!("profiles.modals.groupsEditor.errors.membersRequired").to_string());
        }

        let mut group = Mapping::new();
        group.insert("name".into(), name.as_str().into());
        group.insert("type".into(), self.strategy.into());
        for (key, names) in [("proxies", &self.proxies), ("use", &self.providers)] {
            if !names.is_empty() {
                group.insert(key.into(), names.clone().into());
            }
        }
        for (field, input) in FIELDS.iter().zip(&self.inputs).skip(NAME + 1) {
            if let Some(value) = field.value(&input.read(cx).value())? {
                group.insert(field.yaml.into(), value);
            }
        }
        if !self.exclude_types.is_empty() {
            group.insert("exclude-type".into(), self.exclude_types.join("|").into());
        }
        for ((yaml, ..), enabled) in TOGGLES.into_iter().zip(self.toggles) {
            // The core treats a missing `lazy` as enabled, so turning it off has to be written.
            if enabled || yaml == LAZY {
                group.insert(yaml.into(), enabled.into());
            }
        }
        Ok((name, group.into()))
    }
}

fn toggle_name<T: PartialEq>(names: &mut Vec<T>, name: T) {
    if let Some(index) = names.iter().position(|selected| *selected == name) {
        names.remove(index);
    } else {
        names.push(name);
    }
}

impl ProfilesPage {
    fn edit_group_form(&mut self, cx: &mut Context<Self>, edit: impl FnOnce(&mut GroupForm)) {
        if let ActiveView::SequenceEditor(seq) = &mut self.active_view {
            edit(&mut seq.group);
            cx.notify();
        }
    }

    fn add_group_entry(&mut self, prepend: bool, window: &mut Window, cx: &mut Context<Self>) {
        let ActiveView::SequenceEditor(seq) = &mut self.active_view else {
            return;
        };
        if seq.doc.session.save.busy() {
            return;
        }
        let group = match seq.group.build(cx) {
            Ok((name, _)) if seq.uses_name(&name) => {
                seq.doc.session.error = Some(t!("profiles.modals.groupsEditor.errors.nameExists").to_string());
                cx.notify();
                return;
            }
            Ok((_, group)) => group,
            Err(message) => {
                seq.doc.session.error = Some(message);
                cx.notify();
                return;
            }
        };
        if prepend {
            seq.prepend.insert(0, group);
        } else {
            seq.append.push(group);
        }
        seq.group.inputs[NAME].update(cx, |input, cx| input.set_value("", window, cx));
        seq.mark_visual_changed();
        cx.notify();
    }
}

fn field(form: &GroupForm, index: usize, unit: Option<String>, cx: &Context<ProfilesPage>) -> Div {
    let label = FIELDS[index].label();
    labeled_block(
        label.clone(),
        Input::new(&form.inputs[index])
            .small()
            .aria_label(label)
            .when_some(unit, |input, unit| {
                input.suffix(
                    div()
                        .text_size(px(style::TEXT_SM))
                        .text_color(cx.theme().muted_foreground)
                        .child(unit),
                )
            }),
        cx,
    )
}

fn toggles(form: &GroupForm, range: Range<usize>, cx: &Context<ProfilesPage>) -> Div {
    kit::column().gap(px(6.)).children(range.map(|index| {
        let (yaml, key) = TOGGLES[index];
        let label = crate::ui::locale::tr_dynamic(key);
        kit::row()
            .justify_between()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(12.5))
                    .truncate()
                    .child(label.clone()),
            )
            .child(
                Switch::new(yaml)
                    .small()
                    .checked(form.toggles[index])
                    .accessibility_label(label)
                    .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                        this.edit_group_form(cx, |form| form.toggles[index] = *checked);
                    })),
            )
    }))
}

fn interface_field(form: &GroupForm, interfaces: &[String], cx: &Context<ProfilesPage>) -> Div {
    let label = FIELDS[INTERFACE].label();
    let input = form.inputs[INTERFACE].clone();
    let interfaces = interfaces.to_vec();
    let choose = Button::new("group-interface-menu")
        .ghost()
        .xsmall()
        .dropdown_caret(true)
        .accessibility_label(label.clone())
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
            interfaces
                .iter()
                .fold(menu.scrollable(true).max_h(px(240.)), |menu, name| {
                    let (input, name) = (input.clone(), name.clone());
                    menu.item(PopupMenuItem::new(name.clone()).on_click(move |_, window, cx| {
                        input.update(cx, |input, cx| input.set_value(name.clone(), window, cx));
                    }))
                })
        });
    labeled_block(
        label.clone(),
        Input::new(&form.inputs[INTERFACE])
            .small()
            .aria_label(label)
            .suffix(choose),
        cx,
    )
}

fn proxy_picker(seq: &SequenceEditorState, cx: &Context<ProfilesPage>) -> Div {
    let form = &seq.group;
    let label = t!("profiles.modals.groupsEditor.fields.proxies");
    let matches = form.matches.len();
    let list = uniform_list(
        "group-proxies",
        matches,
        cx.processor(|view, range: Range<usize>, _, cx| {
            let ActiveView::SequenceEditor(seq) = &view.active_view else {
                return Vec::new();
            };
            range
                .filter_map(|row| {
                    let index = *seq.group.matches.get(row)?;
                    let name = seq.policy_options.get(index)?.clone();
                    Some(
                        div().h(px(30.)).w_full().child(
                            Button::new(("group-proxy-chip", index))
                                .small()
                                .w_full()
                                .outline()
                                .selected(seq.group.proxies.contains(&name))
                                .label(policy_label(&name))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.edit_group_form(cx, |form| toggle_name(&mut form.proxies, name.clone()));
                                })),
                        ),
                    )
                })
                .collect()
        }),
    )
    .w_full()
    .h(px(30. * matches.min(5) as f32));

    labeled_block(
        format!("{label} ({})", form.proxies.len()),
        kit::column()
            .gap(px(6.))
            .child(
                Input::new(&form.search)
                    .small()
                    .cleanable(true)
                    .aria_label(t!("shared.placeholders.filter")),
            )
            .child(list)
            .when(!form.proxies.is_empty(), |column| {
                // Selected names can be scrolled away or filtered out of the list.
                column.child(kit::muted(form.proxies.join(", "), cx).truncate())
            }),
        cx,
    )
}

fn advanced_fields(seq: &SequenceEditorState, cx: &Context<ProfilesPage>) -> Div {
    let form = &seq.group;
    let mut types = div().flex().flex_wrap().gap_1();
    for name in EXCLUDE_TYPES {
        types = types.child(
            Button::new(SharedString::from(format!("group-exclude-{name}")))
                .xsmall()
                .outline()
                .selected(form.exclude_types.contains(&name))
                .label(name)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.edit_group_form(cx, |form| toggle_name(&mut form.exclude_types, name));
                })),
        );
    }
    kit::column()
        .gap(px(10.))
        .child(interface_field(form, &seq.interfaces, cx))
        .children(ADVANCED_FIELDS.map(|index| field(form, index, None, cx)))
        .child(labeled_block(
            t!("profiles.modals.groupsEditor.fields.excludeType"),
            types,
            cx,
        ))
        .child(toggles(form, INCLUDE_TOGGLES - 2..INCLUDE_TOGGLES, cx))
}

pub(super) fn render_groups_builder(seq: &SequenceEditorState, cx: &Context<ProfilesPage>) -> Div {
    let form = &seq.group;
    let mut strategies = div().flex().flex_wrap().gap_1p5();
    for strategy in STRATEGIES {
        strategies = strategies.child(
            Button::new(SharedString::from(format!("group-strat-{strategy}")))
                .xsmall()
                .outline()
                .selected(form.strategy == strategy)
                .label(strategy)
                .tooltip(crate::ui::locale::tr_dynamic(&format!(
                    "proxies.components.enums.strategies.{strategy}"
                )))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.edit_group_form(cx, |form| form.strategy = strategy);
                })),
        );
    }

    let providers = (!seq.provider_options.is_empty()).then(|| {
        let mut chips = div().flex().flex_wrap().gap_1();
        for (index, provider) in seq.provider_options.iter().enumerate() {
            let name = provider.clone();
            chips = chips.child(
                Button::new(("group-prov-chip", index))
                    .xsmall()
                    .outline()
                    .selected(form.providers.contains(provider))
                    .label(provider.clone())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.edit_group_form(cx, |form| toggle_name(&mut form.providers, name.clone()));
                    })),
            );
        }
        labeled_block(t!("profiles.modals.groupsEditor.fields.provider"), chips, cx)
    });

    let expand_icon = if form.advanced {
        "ExpandLessRounded"
    } else {
        "ExpandMoreRounded"
    };
    let advanced = dialogs::focus_ring(kit::row().id("group-advanced"), cx)
        .gap(px(6.))
        .h(px(30.))
        .rounded(px(style::RADIUS_SM))
        .cursor_pointer()
        .text_size(px(style::TEXT_MD))
        .child(kit::material(expand_icon, 18., cx.theme().muted_foreground))
        .child(t!("shared.editorModes.advanced"))
        .on_click(cx.listener(|this, _, _, cx| {
            this.edit_group_form(cx, |form| form.advanced = !form.advanced);
        }));

    kit::column()
        .gap(px(10.))
        .child(labeled_block(
            t!("profiles.modals.groupsEditor.fields.type"),
            strategies,
            cx,
        ))
        .child(field(form, NAME, None, cx))
        .child(proxy_picker(seq, cx))
        .children(providers)
        .child(toggles(form, 0..1, cx))
        .child(field(form, URL, None, cx))
        .child(
            div()
                .grid()
                .grid_cols(2)
                .gap_2()
                .child(field(form, INTERVAL, Some(t!("shared.units.seconds").to_string()), cx))
                .child(field(
                    form,
                    TIMEOUT,
                    Some(t!("shared.units.milliseconds").to_string()),
                    cx,
                )),
        )
        .child(toggles(form, INCLUDE_TOGGLES..TOGGLES.len(), cx))
        .child(advanced)
        .when(form.advanced, |column| column.child(advanced_fields(seq, cx)))
        .child(
            kit::row()
                .flex_wrap()
                .pt_1()
                .child(
                    kit::button("group-prepend-btn", t!("profiles.modals.groupsEditor.actions.prepend"))
                        .primary()
                        .icon(IconName::ArrowUp)
                        .on_click(cx.listener(|this, _, window, cx| this.add_group_entry(true, window, cx))),
                )
                .child(
                    kit::button("group-append-btn", t!("profiles.modals.groupsEditor.actions.append"))
                        .outline()
                        .icon(IconName::ArrowDown)
                        .on_click(cx.listener(|this, _, window, cx| this.add_group_entry(false, window, cx))),
                ),
        )
}

impl SequenceEditorState {
    /// Whether an entry that ends up in the config already has this name.
    pub(super) fn uses_name(&self, name: &str) -> bool {
        self.prepend
            .iter()
            .chain(&self.append)
            .chain(
                self.original_items
                    .iter()
                    .filter(|item| item_name(item).is_none_or(|name| !self.delete_set.contains(name))),
            )
            .any(|item| item_name(item) == Some(name))
    }
}
