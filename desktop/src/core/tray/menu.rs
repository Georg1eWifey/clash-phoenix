//! The tray menu as plain data, and the native menu kept in step with it.

use anyhow::Result;
use phoenix_logging::{Type, logging};
use std::mem::discriminant;
use tray_icon::menu::{
    CheckMenuItem, IsMenuItem, Menu, MenuId, MenuItem, MenuItemKind, PredefinedMenuItem, Submenu,
    accelerator::Accelerator,
};

#[derive(Debug, Clone, PartialEq, Eq)]
enum Kind {
    Separator,
    Plain,
    Check(bool),
    Submenu(Vec<Entry>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Entry {
    id: String,
    text: String,
    enabled: bool,
    accelerator: Option<Accelerator>,
    kind: Kind,
}

impl Entry {
    const fn new(id: String, text: String, kind: Kind) -> Self {
        Self {
            id,
            text,
            enabled: true,
            accelerator: None,
            kind,
        }
    }

    pub(super) const fn separator() -> Self {
        Self::new(String::new(), String::new(), Kind::Separator)
    }

    pub(super) fn item(id: impl Into<String>, text: impl Into<String>) -> Self {
        Self::new(id.into(), text.into(), Kind::Plain)
    }

    pub(super) fn check(id: impl Into<String>, text: impl Into<String>, checked: bool) -> Self {
        Self::new(id.into(), text.into(), Kind::Check(checked))
    }

    pub(super) fn submenu(id: impl Into<String>, text: impl Into<String>, children: Vec<Self>) -> Self {
        Self::new(id.into(), text.into(), Kind::Submenu(children))
    }

    pub(super) const fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub(super) fn accelerator(mut self, key: Option<&str>) -> Self {
        self.accelerator = key.and_then(parse_accelerator);
        self
    }

    /// Whether one native item can show both.
    fn shares_item_with(&self, other: &Self) -> bool {
        self.id == other.id
            && self.accelerator == other.accelerator
            && discriminant(&self.kind) == discriminant(&other.kind)
    }
}

fn parse_accelerator(key: &str) -> Option<Accelerator> {
    key.parse()
        .inspect_err(|err| {
            logging!(
                warn,
                Type::Tray,
                "Ignoring invalid tray menu accelerator `{key}`: {err}"
            );
        })
        .ok()
}

/// Lists every entry before its children, with its depth. [`NativeMenu`] keeps its items in this order.
fn flatten<'a>(entries: &'a [Entry], depth: usize, flat: &mut Vec<(usize, &'a Entry)>) {
    for entry in entries {
        flat.push((depth, entry));
        if let Kind::Submenu(children) = &entry.kind {
            flatten(children, depth + 1, flat);
        }
    }
}

fn flat(entries: &[Entry]) -> Vec<(usize, &Entry)> {
    let mut flat = Vec::new();
    flatten(entries, 0, &mut flat);
    flat
}

#[derive(Debug, PartialEq, Eq)]
enum Change<'a> {
    Text(&'a str),
    Enabled(bool),
    Checked(bool),
}

/// What turns `old` into `new` in place, by item position. `None` if items were added, removed or moved.
fn changes<'a>(old: &[Entry], new: &'a [Entry]) -> Option<Vec<(usize, Change<'a>)>> {
    let (old, new) = (flat(old), flat(new));
    if old.len() != new.len() {
        return None;
    }
    let mut changes = Vec::new();
    for (index, ((old_depth, old), (new_depth, new))) in old.into_iter().zip(new).enumerate() {
        if old_depth != new_depth || !old.shares_item_with(new) {
            return None;
        }
        if old.text != new.text {
            changes.push((index, Change::Text(&new.text)));
        }
        if old.enabled != new.enabled {
            changes.push((index, Change::Enabled(new.enabled)));
        }
        if let (Kind::Check(before), Kind::Check(after)) = (&old.kind, &new.kind)
            && before != after
        {
            changes.push((index, Change::Checked(*after)));
        }
    }
    Some(changes)
}

/// The native items of the menu on screen. Must stay on the thread that owns the tray icon.
pub(super) struct NativeMenu {
    entries: Vec<Entry>,
    items: Vec<MenuItemKind>,
}

impl NativeMenu {
    pub(super) fn build(entries: Vec<Entry>) -> Result<(Menu, Self)> {
        let menu = Menu::new();
        let mut items = Vec::new();
        append_all(&entries, &|item| menu.append(item), &mut items)?;
        Ok((menu, Self { entries, items }))
    }

    /// Shows `entries` without replacing any native item. Returns them if only a new menu can.
    pub(super) fn update(&mut self, entries: Vec<Entry>) -> std::result::Result<(), Vec<Entry>> {
        let Some(changes) = changes(&self.entries, &entries) else {
            return Err(entries);
        };
        for (index, change) in changes {
            if let Some(item) = self.items.get(index) {
                apply(item, &change);
            }
        }
        self.entries = entries;
        Ok(())
    }

    /// A click flips a check mark before the app decides anything, so put back what the entry says.
    pub(super) fn undo_native_toggle(&self, id: &MenuId) {
        for ((_, entry), item) in flat(&self.entries).into_iter().zip(&self.items) {
            if let Kind::Check(checked) = entry.kind
                && entry.id == id.as_ref()
            {
                apply(item, &Change::Checked(checked));
            }
        }
    }
}

fn append_all(
    entries: &[Entry],
    append: &dyn Fn(&dyn IsMenuItem) -> tray_icon::menu::Result<()>,
    items: &mut Vec<MenuItemKind>,
) -> Result<()> {
    for entry in entries {
        let Entry {
            id,
            text,
            enabled,
            accelerator,
            kind,
        } = entry;
        match kind {
            Kind::Separator => {
                let item = PredefinedMenuItem::separator();
                append(&item)?;
                items.push(MenuItemKind::Predefined(item));
            }
            Kind::Plain => {
                let item = MenuItem::with_id(id, text, *enabled, *accelerator);
                append(&item)?;
                items.push(MenuItemKind::MenuItem(item));
            }
            Kind::Check(checked) => {
                let item = CheckMenuItem::with_id(id, text, *enabled, *checked, *accelerator);
                append(&item)?;
                items.push(MenuItemKind::Check(item));
            }
            Kind::Submenu(children) => {
                let submenu = Submenu::with_id(id, text, *enabled);
                items.push(MenuItemKind::Submenu(submenu.clone()));
                append_all(children, &|item| submenu.append(item), items)?;
                append(&submenu)?;
            }
        }
    }
    Ok(())
}

fn apply(item: &MenuItemKind, change: &Change<'_>) {
    match (item, change) {
        (MenuItemKind::MenuItem(item), Change::Text(text)) => item.set_text(text),
        (MenuItemKind::MenuItem(item), Change::Enabled(enabled)) => item.set_enabled(*enabled),
        (MenuItemKind::Check(item), Change::Text(text)) => item.set_text(text),
        (MenuItemKind::Check(item), Change::Enabled(enabled)) => item.set_enabled(*enabled),
        (MenuItemKind::Check(item), Change::Checked(checked)) => item.set_checked(*checked),
        (MenuItemKind::Submenu(item), Change::Text(text)) => item.set_text(text),
        (MenuItemKind::Submenu(item), Change::Enabled(enabled)) => item.set_enabled(*enabled),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn menu(mode: &str, node: &str, delay: &str) -> Vec<Entry> {
        let nodes = ["A", "B"]
            .map(|name| Entry::check(format!("proxy_{name}"), format!("{name} | {delay}"), name == node))
            .into();
        vec![
            Entry::item("open", "Open").accelerator(Some("Ctrl+O")),
            Entry::separator(),
            Entry::submenu("modes", mode, vec![Entry::check("rule", "Rule", mode == "rule")]),
            Entry::submenu("group", "Group", nodes),
        ]
    }

    #[test]
    fn an_unchanged_menu_touches_nothing() {
        assert_eq!(
            changes(&menu("rule", "A", "9ms"), &menu("rule", "A", "9ms")),
            Some(Vec::new())
        );
    }

    #[test]
    fn a_new_selection_moves_only_two_check_marks() {
        assert_eq!(
            changes(&menu("rule", "A", "9ms"), &menu("rule", "B", "9ms")),
            Some(vec![(5, Change::Checked(false)), (6, Change::Checked(true))])
        );
    }

    #[test]
    fn labels_and_availability_change_in_place() {
        let old = menu("rule", "A", "9ms");
        let mut new = menu("global", "A", "9ms");
        new[0] = new[0].clone().enabled(false);

        assert_eq!(
            changes(&old, &new),
            Some(vec![
                (0, Change::Enabled(false)),
                (2, Change::Text("global")),
                (3, Change::Checked(false)),
            ])
        );
    }

    #[test]
    fn a_different_layout_needs_a_new_menu() {
        let old = menu("rule", "A", "9ms");

        let mut added = old.clone();
        added.push(Entry::item("quit", "Quit"));
        assert_eq!(changes(&old, &added), None);

        let mut rebound = old.clone();
        rebound[0] = Entry::item("open", "Open").accelerator(Some("Ctrl+P"));
        assert_eq!(changes(&old, &rebound), None);

        // The same items in the same order, but the last one left its submenu.
        let inside = [Entry::submenu("s", "S", vec![Entry::item("a", "A")])];
        let outside = [Entry::submenu("s", "S", Vec::new()), Entry::item("a", "A")];
        assert_eq!(changes(&inside, &outside), None);
    }

    /// Other platforms need a running GUI toolkit to create native items.
    #[cfg(windows)]
    #[test]
    fn native_items_follow_their_entries() -> Result<()> {
        fn state(native: &NativeMenu) -> Vec<(String, bool, Option<bool>)> {
            native
                .items
                .iter()
                .filter_map(|item| match item {
                    MenuItemKind::MenuItem(item) => Some((item.text(), item.is_enabled(), None)),
                    MenuItemKind::Check(item) => Some((item.text(), item.is_enabled(), Some(item.is_checked()))),
                    MenuItemKind::Submenu(item) => Some((item.text(), item.is_enabled(), None)),
                    _ => None,
                })
                .collect()
        }

        let (_menu, mut native) = NativeMenu::build(menu("rule", "A", "9ms"))?;
        let mut target = menu("global", "B", "12ms");
        target[0] = target[0].clone().enabled(false);
        let (_fresh_menu, fresh) = NativeMenu::build(target.clone())?;

        assert_ne!(state(&native), state(&fresh));
        assert!(native.update(target).is_ok());
        assert_eq!(state(&native), state(&fresh), "in place must look like a rebuild");

        for item in &native.items {
            if let MenuItemKind::Check(item) = item {
                item.set_checked(!item.is_checked());
                native.undo_native_toggle(item.id());
            }
        }
        assert_eq!(
            state(&native),
            state(&fresh),
            "a click alone must not move a check mark"
        );

        assert!(native.update(vec![Entry::item("open", "Open")]).is_err());
        Ok(())
    }
}
