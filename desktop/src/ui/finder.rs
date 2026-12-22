//! A keyboard path to each page and the same destinations as Settings search.
use gpui::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render,
    ScrollHandle, StatefulInteractiveElement as _, Styled as _, WeakEntity, Window, div, prelude::FluentBuilder as _,
    px,
};
use gpui_component::{
    ActiveTheme as _, WindowExt as _,
    input::{Input, InputEvent, InputState},
};

use super::{
    Page, Workspace,
    kit::{column, material, row, tr},
    settings,
};

pub(super) const MODIFIER: &str = if cfg!(target_os = "macos") { "⌘" } else { "Ctrl" };

struct Destination {
    page: Page,
    key: Option<&'static str>,
    label: String,
    hint: String,
}

fn destinations(pages: &[Page], query: &str) -> Vec<Destination> {
    let query = query.trim().to_lowercase();
    let mut entries = Vec::new();
    for (index, &page) in pages.iter().enumerate() {
        let label = page.title();
        let (key, english, _) = page.details();
        let name = format!("{label} {key} {english}").to_lowercase();
        if query.is_empty() || query.split_whitespace().all(|word| name.contains(word)) {
            entries.push(Destination {
                page,
                key: None,
                label,
                hint: format!("{MODIFIER} {}", index + 1),
            });
        }
    }
    for (key, label, hint) in settings::destinations(&query) {
        entries.push(Destination {
            page: Page::Settings,
            key: Some(key),
            label,
            hint,
        });
    }
    entries
}

pub(super) struct Finder {
    workspace: WeakEntity<Workspace>,
    input: Entity<InputState>,
    pages: Vec<Page>,
    matches: Vec<Destination>,
    selected: usize,
    scroll: ScrollHandle,
}

impl Finder {
    pub(super) fn open(pages: Vec<Page>, window: &mut Window, cx: &mut Context<Workspace>) {
        if window.has_active_dialog(cx) {
            return;
        }
        let workspace = cx.weak_entity();
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr(
                "layout.components.navigation.findPlaceholder",
                "Find a page or setting",
            ))
        });
        let search = cx.new(|cx: &mut Context<Self>| {
            cx.subscribe(&input, |view, state, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    view.matches = destinations(&view.pages, &state.read(cx).value());
                    view.selected = 0;
                    view.scroll.set_offset(gpui::point(px(0.), px(0.)));
                    cx.notify();
                }
            })
            .detach();
            Self {
                workspace,
                input: input.clone(),
                matches: destinations(&pages, ""),
                pages,
                selected: 0,
                scroll: ScrollHandle::new(),
            }
        });
        window.open_dialog(cx, move |dialog, window, cx| {
            let confirm = search.clone();
            dialog
                .entrance(gpui_component::dialog::DialogEntrance::Fade)
                .on_ok(move |_, window, cx| {
                    confirm.update(cx, |view, cx| view.choose(view.selected, window, cx));
                    false
                })
                .w(px(550.).min(window.viewport_size().width - px(42.)))
                .margin_top(px(50.))
                .close_button(false)
                .bg(cx.theme().background)
                .child(search.clone())
        });
        cx.on_next_frame(window, move |_, window, cx| {
            if window.has_active_dialog(cx) {
                cx.focus_view(&input, window);
            }
        });
    }

    fn choose(&self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(destination) = self.matches.get(index) else {
            return;
        };
        let (page, key) = (destination.page, destination.key);
        let query = self.input.read(cx).value().to_string();
        let workspace = self.workspace.clone();
        window.close_dialog(cx);
        window.defer(cx, move |window, cx| {
            let _ = workspace.update(cx, |workspace, cx| {
                workspace.navigate(page, window, cx);
                if let Some(key) = key
                    && let Some(settings) = &workspace.settings
                {
                    settings.update(cx, |view, cx| view.reveal(query, key, window, cx));
                }
            });
        });
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.matches.len();
        match event.keystroke.key.as_str() {
            "enter" => self.choose(self.selected, window, cx),
            "escape" => window.close_dialog(cx),
            key @ ("up" | "down") if count > 0 => {
                self.selected = (self.selected + if key == "up" { count - 1 } else { 1 }) % count;
                self.scroll.scroll_to_item(self.selected);
                cx.notify();
            }
            _ => return,
        }
        cx.stop_propagation();
        window.prevent_default();
    }
}

impl Render for Finder {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (accent, muted) = (theme.primary, theme.muted_foreground);
        let max_height = (window.viewport_size().height - px(210.)).min(px(368.));
        let entries = div()
            .id("finder-results")
            .w_full()
            .max_h(max_height)
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .children(self.matches.iter().enumerate().map(|(i, entry)| {
                let selected = self.selected == i;
                let color = if selected { accent } else { muted };
                row()
                    .id(("destination", i))
                    .w_full()
                    .min_w_0()
                    .h(px(43.))
                    .gap(px(10.))
                    .rounded(px(8.))
                    .px(px(10.))
                    .cursor_pointer()
                    .text_size(px(14.))
                    .when_else(
                        selected,
                        |d| d.bg(accent.opacity(0.12)).text_color(accent),
                        |d| d.hover(move |s| s.bg(accent.opacity(0.06))),
                    )
                    .child(material(entry.page.details().2, 18., color))
                    .child(div().flex_1().min_w_0().truncate().child(entry.label.clone()))
                    .child(
                        div()
                            .max_w(gpui::relative(0.48))
                            .truncate()
                            .text_size(px(11.))
                            .text_color(color)
                            .child(entry.hint.clone()),
                    )
                    .on_click(cx.listener(move |view, _, window, cx| view.choose(i, window, cx)))
            }))
            .when(self.matches.is_empty(), |d| {
                d.child(
                    div()
                        .p_4()
                        .text_center()
                        .text_color(muted)
                        .child(tr("shared.statuses.empty", "Empty")),
                )
            });
        let entries = super::kit::scroll_frame(entries, &self.scroll).w_full();
        column()
            .size_auto()
            .gap(px(8.))
            .capture_key_down(cx.listener(Self::key))
            .child(
                row()
                    .w_full()
                    .gap(px(9.))
                    .pb(px(8.))
                    .border_b_1()
                    .border_color(theme.border)
                    .child(material("SearchRounded", 22., accent))
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&self.input)
                                .appearance(false)
                                .bordered(false)
                                .cleanable(true),
                        ),
                    )
                    .child(
                        div()
                            .id("finder-close")
                            .text_size(px(11.))
                            .text_color(muted)
                            .rounded(px(5.))
                            .px(px(6.))
                            .border_1()
                            .border_color(theme.border)
                            .cursor_pointer()
                            .child("Esc")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
            )
            .child(entries)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_shortcuts_follow_custom_order_and_settings_are_reachable() {
        super::super::locale::select(Some("en"));
        let pages = [Page::Logs, Page::Settings, Page::Rules];
        let results = destinations(&pages, "LOGS");
        assert_eq!(results.first().map(|entry| entry.page), Some(Page::Logs));
        assert_eq!(
            results.first().map(|entry| entry.hint.clone()),
            Some(format!("{MODIFIER} 1"))
        );
        assert!(destinations(&pages, "dns").iter().any(|entry| entry.key.is_some()));
        assert_eq!(destinations(&pages, "").len(), pages.len());
    }
}
