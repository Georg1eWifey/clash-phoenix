//! The blocklists and allowed sites of one profile. Every change applies at once.

use super::{ProfilesModal, ProfilesPage, actions::read_snapshot, dialogs, format::describe_failure};
use crate::{
    config::AdBlock,
    feat::ad_block::{self, AdBlockChange, CATALOG, CopyState},
    ui::{
        format::profile_time,
        kit,
        locale::{t, tr_dynamic},
        style,
    },
};
use gpui::{
    AnyElement, App, AppContext as _, Context, Div, Entity, FontWeight, InteractiveElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, prelude::FluentBuilder as _,
    px,
};
use gpui_component::{
    ActiveTheme as _, Disableable as _,
    input::{Input, InputEvent, InputState},
};
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Lists,
    Sites,
}

pub(super) struct AdBlockModal {
    uid: String,
    tab: Tab,
    /// Narrows the lists, or holds the address of another one.
    query: Entity<InputState>,
    site: Entity<InputState>,
    copies: HashMap<String, CopyState>,
    load: kit::AsyncJob,
    error: Option<String>,
    _subscriptions: [Subscription; 2],
}

/// The change being applied. It outlives the window, which may be closed meanwhile.
#[derive(Default)]
pub(super) struct PendingChange {
    job: kit::AsyncJob,
    uid: String,
    change: Option<AdBlockChange>,
}

/// One row: a list of the catalog, one the user added, or the address being typed.
struct Entry {
    list: String,
    name: SharedString,
    description: SharedString,
    home: String,
    added: bool,
}

fn entries(settings: &AdBlock, query: &str) -> Vec<Entry> {
    let added = |list: &str| settings.lists.iter().any(|entry| entry == list);
    let own = |list: &str| Entry {
        list: list.to_owned(),
        name: list.to_owned().into(),
        description: t!("profiles.modals.adBlock.customHint"),
        home: list.to_owned(),
        added: added(list),
    };
    let typed = ad_block::list_address(query);
    let custom = settings
        .lists
        .iter()
        .filter(|list| ad_block::list_address(list).is_some())
        .map(|list| own(list));
    if let Some(address) = typed {
        return vec![own(&address)];
    }
    let query = query.trim().to_lowercase();
    let known = CATALOG.iter().map(|list| Entry {
        list: list.id.to_owned(),
        name: list.name.into(),
        description: tr_dynamic(&format!("profiles.modals.adBlock.lists.{}", list.id)),
        home: list.home.to_owned(),
        added: added(list.id),
    });
    custom
        .chain(known)
        .filter(|entry| {
            [&entry.name, &entry.description]
                .iter()
                .any(|text| text.to_lowercase().contains(&query))
        })
        .collect()
}

/// `56102` as `56,102`.
fn grouped(number: usize) -> String {
    let digits = number.to_string();
    let mut text = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

fn field(input: &Entity<InputState>, icon: &'static str, cx: &App) -> Div {
    let theme = cx.theme();
    kit::row()
        .flex_1()
        .min_w_0()
        .h(px(36.))
        .pl(px(10.))
        .gap(px(4.))
        .rounded(px(style::RADIUS_MD))
        .border_1()
        .border_color(theme.border)
        .bg(theme.background)
        .child(kit::material(icon, 18., theme.muted_foreground))
        .child(
            Input::new(input)
                .appearance(false)
                .text_size(px(14.))
                .cleanable(true)
                .h(px(34.)),
        )
}

impl ProfilesPage {
    pub(super) fn open_ad_block(&mut self, uid: String, window: &mut Window, cx: &mut Context<Self>) {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder(t!("profiles.modals.adBlock.search")));
        let site = cx.new(|cx| InputState::new(window, cx).placeholder("example.com"));
        let subscriptions = [
            cx.subscribe_in(&query, window, |page, _, event: &InputEvent, _, cx| match event {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. } => page.add_typed_list(cx),
                _ => {}
            }),
            cx.subscribe_in(&site, window, |page, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    page.allow_typed_site(window, cx);
                }
            }),
        ];
        self.modal = Some(ProfilesModal::AdBlock(Box::new(AdBlockModal {
            uid,
            tab: Tab::Lists,
            query,
            site,
            copies: HashMap::new(),
            load: Default::default(),
            error: None,
            _subscriptions: subscriptions,
        })));
        self.load_list_copies(cx);
        cx.notify();
    }

    /// Follows a new snapshot, which also arrives after lists were renewed in the background.
    pub(super) fn sync_ad_block(&mut self, cx: &mut Context<Self>) {
        let Some(ProfilesModal::AdBlock(modal)) = &self.modal else {
            return;
        };
        if self.get_profile_item(&modal.uid).is_some() {
            self.load_list_copies(cx);
        } else {
            self.close_modal(cx);
        }
    }

    fn load_list_copies(&self, cx: &mut Context<Self>) {
        let Some(ProfilesModal::AdBlock(modal)) = &self.modal else {
            return;
        };
        let own = self.get_profile_item(&modal.uid).map_or_default(|item| {
            let lists = item.ad_block.lists.iter();
            lists.map(ToString::to_string).collect::<Vec<_>>()
        });
        let lists = CATALOG.iter().map(|list| list.id.to_owned()).chain(own).collect();
        modal.load.start(cx, ad_block::copy_states(lists), |page, result, _| {
            if let (Some(ProfilesModal::AdBlock(modal)), Ok(copies)) = (&mut page.modal, result) {
                modal.copies = copies;
            }
        });
    }

    fn change_ad_block(&mut self, change: AdBlockChange, cx: &mut Context<Self>) {
        let Some(ProfilesModal::AdBlock(modal)) = &mut self.modal else {
            return;
        };
        if self.ad_block.job.busy() {
            return;
        }
        modal.error = None;
        let uid = modal.uid.clone();
        self.ad_block.uid.clone_from(&uid);
        self.ad_block.change = Some(change.clone());
        let work = async move {
            ad_block::change_ad_block(&uid, change).await?;
            Ok(read_snapshot().await)
        };
        self.ad_block.job.start(cx, work, |page, result, cx| {
            page.ad_block.change = None;
            match result {
                Ok(snapshot) => {
                    // One requested before the change would bring back the previous state.
                    page.snapshot_job.cancel();
                    page.apply_snapshot(snapshot, cx);
                }
                Err(error) => {
                    let message = describe_failure(&error);
                    match &mut page.modal {
                        Some(ProfilesModal::AdBlock(modal)) if modal.uid == page.ad_block.uid => {
                            modal.error = Some(message);
                        }
                        _ => kit::error(message),
                    }
                }
            }
        });
    }

    fn add_typed_list(&mut self, cx: &mut Context<Self>) {
        let Some(ProfilesModal::AdBlock(modal)) = &self.modal else {
            return;
        };
        if let Some(address) = ad_block::list_address(&modal.query.read(cx).value()) {
            self.change_ad_block(AdBlockChange::AddList(address), cx);
        }
    }

    fn allow_typed_site(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ProfilesModal::AdBlock(modal)) = &mut self.modal else {
            return;
        };
        let text = modal.site.read(cx).value();
        if text.trim().is_empty() || self.ad_block.job.busy() {
            return;
        }
        if let Some(domain) = ad_block::site_domain(&text) {
            modal.site.update(cx, |input, cx| input.set_value("", window, cx));
            self.change_ad_block(AdBlockChange::Allow(domain), cx);
        } else {
            modal.error = Some(t!("profiles.modals.adBlock.errors.site").to_string());
            cx.notify();
        }
    }

    pub(super) fn render_ad_block(
        &self,
        modal: &AdBlockModal,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let item = self.get_profile_item(&modal.uid);
        let settings = item.map_or_default(|item| item.ad_block.clone());
        let name = item
            .and_then(|item| item.name.as_deref())
            .unwrap_or_default()
            .to_owned();
        let busy = self.ad_block.job.busy();

        let tab = |id, tab, label: SharedString| {
            dialogs::segment(id, modal.tab == tab, cx)
                .child(label)
                .on_click(cx.listener(move |page, _, _, cx| {
                    if let Some(ProfilesModal::AdBlock(modal)) = &mut page.modal {
                        modal.tab = tab;
                        modal.error = None;
                        cx.notify();
                    }
                }))
        };
        let tabs = dialogs::segments(cx)
            .child(tab(
                "ad-block-lists",
                Tab::Lists,
                t!("profiles.modals.adBlock.tabs.lists"),
            ))
            .child(tab(
                "ad-block-sites",
                Tab::Sites,
                t!("profiles.modals.adBlock.tabs.sites"),
            ));
        let page = cx.weak_entity();
        let switch = (!settings.lists.is_empty()).then(|| {
            kit::row()
                .child(
                    div()
                        .text_size(px(style::TEXT_MD))
                        .child(t!("profiles.modals.adBlock.active")),
                )
                .child(kit::toggle(
                    "ad-block-active",
                    !settings.paused,
                    !busy,
                    cx,
                    move |on, _, cx| {
                        let change = AdBlockChange::Pause(!on);
                        let _ = page.update(cx, |page, cx| page.change_ad_block(change, cx));
                    },
                ))
        });

        // What the title, tabs, field, hint and footer take around the list.
        let height = (f32::from(window.viewport_size().height) - 400.).clamp(140., 520.);
        let content = match modal.tab {
            Tab::Lists => self.render_lists(modal, &settings, height, cx),
            Tab::Sites => self.render_sites(modal, &settings, height, cx),
        };
        let body = kit::column()
            .gap(px(10.))
            .when(!name.is_empty(), |body| body.child(kit::muted(name, cx).truncate()))
            .child(
                kit::row()
                    .flex_wrap()
                    .justify_between()
                    .child(tabs.min_w(px(280.)))
                    .children(switch),
            )
            .children(modal.error.as_ref().map(|error| dialogs::error_banner(error, None, cx)))
            .child(content);
        let footer = dialogs::primary_button("ad-block-close", t!("shared.actions.close"))
            .on_click(cx.listener(|page, _, _, cx| page.close_modal(cx)));
        kit::modal_frame(
            kit::Modal {
                id: "profile-ad-block",
                focus: &self.dialog_focus,
                title: t!("profiles.modals.adBlock.title"),
                width: 720.,
                busy: false,
            },
            body,
            footer,
            false,
            cx.listener(|page, _, _, cx| page.close_modal(cx)),
            window,
            cx,
        )
    }

    fn render_lists(&self, modal: &AdBlockModal, settings: &AdBlock, height: f32, cx: &Context<Self>) -> Div {
        let entries = entries(settings, &modal.query.read(cx).value());
        let theme = cx.theme();
        let now = chrono::Local::now().timestamp();
        let rows = div()
            .id("ad-block-list")
            .h(px(height))
            .overflow_y_scroll()
            .rounded(px(style::RADIUS_MD))
            .border_1()
            .border_color(theme.border)
            .when(entries.is_empty(), |rows| {
                rows.child(kit::muted(t!("shared.statuses.empty"), cx).p(px(14.)))
            })
            .children(
                entries
                    .into_iter()
                    .enumerate()
                    .map(|(index, entry)| self.render_list(index, entry, modal, now, cx)),
            );
        kit::column()
            .gap(px(10.))
            .child(field(&modal.query, "SearchRounded", cx))
            .child(rows)
            .child(kit::muted(t!("profiles.modals.adBlock.hint"), cx).text_size(px(style::TEXT_SM)))
    }

    /// Whether the change being applied belongs to the shown profile and is the one asked about.
    fn is_applying(&self, uid: &str, matches: impl Fn(&AdBlockChange) -> bool) -> bool {
        self.ad_block.uid == uid && self.ad_block.change.as_ref().is_some_and(matches)
    }

    fn render_list(&self, index: usize, entry: Entry, modal: &AdBlockModal, now: i64, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let (modal_uid, copy) = (&modal.uid, modal.copies.get(&entry.list));
        let Entry {
            list,
            name,
            description,
            home,
            added,
        } = entry;
        let change = if added {
            AdBlockChange::RemoveList(list)
        } else {
            AdBlockChange::AddList(list)
        };
        let applying = self.is_applying(modal_uid, |pending| *pending == change);
        let button = if added {
            dialogs::danger_button(("ad-block-remove", index), t!("profiles.modals.adBlock.remove"))
        } else {
            dialogs::primary_button(("ad-block-add", index), t!("profiles.modals.adBlock.add"))
        }
        .h(px(32.))
        .flex_shrink_0()
        .disabled(self.ad_block.job.busy())
        .when(applying, kit::loading_button)
        .on_click(cx.listener(move |page, _, _, cx| page.change_ad_block(change.clone(), cx)));

        // Separate texts, since one text would mix them up in a language written from right to left.
        let facts = copy.map(|copy| {
            let count = t!("profiles.modals.adBlock.entries").replace("{{count}}", &grouped(copy.domains));
            let time = profile_time(copy.updated, now);
            let updated = t!("profiles.modals.adBlock.updated").replace("{{time}}", &time);
            ["•".to_owned(), count, "•".to_owned(), updated]
        });
        let address = home.trim_start_matches("https://").trim_end_matches('/').to_owned();
        let link = dialogs::focus_ring(div().id(("ad-block-home", index)), cx)
            .min_w_0()
            .truncate()
            .text_color(theme.link)
            .cursor_pointer()
            .hover(|link| link.underline())
            .child(address)
            .on_click(cx.listener(move |page, _, _, cx| page.open_home_url(home.clone(), cx)));
        kit::row()
            .gap(px(14.))
            .px(px(14.))
            .py(px(10.))
            .border_b_1()
            .border_color(theme.border)
            .relative()
            .when(added, |row| {
                row.child(div().absolute().left_0().top_0().bottom_0().w(px(3.)).bg(theme.primary))
            })
            .child(
                kit::column()
                    .gap(px(3.))
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .text_size(px(style::TEXT_LG))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(name),
                    )
                    .child(kit::muted(description, cx).text_size(px(style::TEXT_MD)))
                    .child(
                        kit::row()
                            .gap(px(6.))
                            .text_size(px(style::TEXT_SM))
                            .text_color(theme.muted_foreground)
                            .child(link)
                            .children(
                                facts
                                    .into_iter()
                                    .flatten()
                                    .map(|fact| div().flex_shrink_0().child(fact)),
                            ),
                    ),
            )
            .child(button)
    }

    fn render_sites(&self, modal: &AdBlockModal, settings: &AdBlock, height: f32, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let busy = self.ad_block.job.busy();
        let adding = self.is_applying(&modal.uid, |change| matches!(change, AdBlockChange::Allow(_)));
        let add = dialogs::primary_button("ad-block-allow", t!("profiles.modals.adBlock.add"))
            .h(px(36.))
            .disabled(busy)
            .when(adding, kit::loading_button)
            .on_click(cx.listener(|page, _, window, cx| page.allow_typed_site(window, cx)));
        let rows = div()
            .id("ad-block-allowed")
            .h(px(height))
            .overflow_y_scroll()
            .rounded(px(style::RADIUS_MD))
            .border_1()
            .border_color(theme.border)
            .when(settings.allowed.is_empty(), |rows| {
                rows.child(kit::muted(t!("shared.statuses.empty"), cx).p(px(14.)))
            })
            .children(settings.allowed.iter().enumerate().map(|(index, site)| {
                let site = site.to_string();
                let change = AdBlockChange::Disallow(site.clone());
                kit::row()
                    .justify_between()
                    .px(px(14.))
                    .py(px(6.))
                    .border_b_1()
                    .border_color(theme.border)
                    .child(div().min_w_0().truncate().child(site))
                    .child(
                        kit::icon_button(
                            ("ad-block-disallow", index),
                            kit::ButtonIcon::Compact("DeleteOutlineRounded", theme.danger),
                            t!("shared.actions.delete"),
                            cx,
                        )
                        .disabled(busy)
                        .on_click(cx.listener(move |page, _, _, cx| page.change_ad_block(change.clone(), cx))),
                    )
            }));
        kit::column()
            .gap(px(10.))
            .child(kit::row().child(field(&modal.site, "LanguageRounded", cx)).child(add))
            .child(rows)
            .child(kit::muted(t!("profiles.modals.adBlock.sitesHint"), cx).text_size(px(style::TEXT_SM)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::locale;

    #[test]
    fn a_typed_address_is_offered_and_words_narrow_the_lists() {
        locale::select(Some("en"));
        let own = "https://lists.example/mine.txt";
        let settings = AdBlock {
            lists: vec![own.into(), "easylist".into()],
            ..AdBlock::default()
        };
        let shown = |query: &str| -> Vec<(String, bool)> {
            let rows = entries(&settings, query).into_iter();
            rows.map(|entry| (entry.list, entry.added)).collect()
        };
        let all = shown("");
        assert_eq!(all.len(), CATALOG.len() + 1);
        assert_eq!(all[0], (own.to_owned(), true));
        assert_eq!(all.iter().filter(|(_, added)| *added).count(), 2);
        assert_eq!(shown(own), [(own.to_owned(), true)]);
        assert_eq!(
            shown(" https://other.example/list "),
            [("https://other.example/list".to_owned(), false)]
        );
        assert_eq!(shown("OISD"), [("oisd".to_owned(), false)]);
        assert!(shown("no such list").is_empty());
    }

    #[test]
    fn every_list_is_described() {
        for list in CATALOG {
            let key = format!("profiles.modals.adBlock.lists.{}", list.id);
            assert_ne!(locale::en_text(&key), key);
        }
    }

    #[test]
    fn counts_are_grouped_in_thousands() {
        let shown = [0, 955, 1000, 56_102, 1_234_567].map(grouped);
        assert_eq!(shown, ["0", "955", "1,000", "56,102", "1,234,567"]);
    }
}
