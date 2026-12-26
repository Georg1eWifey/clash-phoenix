use std::{cell::Cell, rc::Rc};

use gpui::{
    Context, Div, Entity, Focusable as _, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _,
    Pixels, ScrollHandle, StatefulInteractiveElement as _, Styled as _, Window, canvas, div, point,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    ActiveTheme as _,
    button::ButtonVariants as _,
    input::{Input, InputState},
};

use super::{Panel, Settings, catalog, kit};
use crate::ui::{locale::t, style};

pub(super) struct Search {
    pub input: Entity<InputState>,
    query: String,
    placeholder: String,
    results: Vec<catalog::Match>,
    selected: usize,
    scroll: ScrollHandle,
    original_offset: Pixels,
    pub target: Option<&'static str>,
    reveal: Rc<Cell<bool>>,
}

impl Search {
    pub(super) fn new(input: Entity<InputState>) -> Self {
        Self {
            input,
            query: String::new(),
            placeholder: String::new(),
            results: Vec::new(),
            selected: 0,
            scroll: ScrollHandle::new(),
            original_offset: px(0.),
            target: None,
            reveal: Rc::default(),
        }
    }

    pub(super) fn showing_results(&self) -> bool {
        !self.query.trim().is_empty() && self.target.is_none()
    }

    pub(super) fn update_language(&mut self) {
        let placeholder = t!("settings.search.placeholder").to_string();
        if self.placeholder != placeholder {
            self.placeholder = placeholder;
            self.results = catalog::search(&self.query);
            self.selected = 0;
        }
    }

    pub(super) fn change(&mut self, query: String, page: &ScrollHandle) {
        if query == self.query {
            return;
        }
        if self.query.trim().is_empty() && !query.trim().is_empty() {
            self.original_offset = page.offset().y;
        } else if !self.query.trim().is_empty() && query.trim().is_empty() {
            page.set_offset(point(px(0.), self.original_offset));
        }
        self.results = catalog::search(&query);
        self.query = query;
        self.selected = 0;
        self.target = None;
        self.scroll.set_offset(point(px(0.), px(0.)));
    }

    pub(super) fn highlight(&self, scroll: &ScrollHandle, accent: gpui::Hsla) -> Div {
        let scroll = scroll.clone();
        let reveal = std::rc::Rc::clone(&self.reveal);
        div().absolute().inset_0().border_2().border_color(accent).child(
            canvas(
                move |bounds, window, _| {
                    if reveal.replace(false) {
                        let viewport = scroll.bounds();
                        let offset = scroll.offset().y + viewport.center().y - bounds.center().y;
                        window.on_next_frame(move |window, _| {
                            scroll.set_offset(point(px(0.), offset.min(px(0.))));
                            window.refresh();
                        });
                    }
                },
                |_, _, _, _| {},
            )
            .size_full(),
        )
    }
}

impl Settings {
    fn restore_results(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.target = None;
        cx.focus_view(&self.search.input, window);
        cx.notify();
    }

    fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search
            .input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.search.change(String::new(), &self.scroll);
        cx.notify();
        cx.focus_view(&self.search.input, window);
    }

    pub(in crate::ui) fn reveal(&mut self, query: String, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.search
            .input
            .update(cx, |input, cx| input.set_value(query.clone(), window, cx));
        self.search.change(query, &self.scroll);
        if let Some(index) = self.search.results.iter().position(|entry| entry.key == key) {
            self.locate(index, window, cx);
        }
    }

    fn locate(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.search.results.get(index) else {
            return;
        };
        self.search.selected = index;
        if let Some(panel) = entry.panel {
            let (title, fallback) = (entry.title.clone(), entry.fallback.clone());
            if self.active.is_some() {
                return;
            }
            self.open(panel, window, cx);
            match panel {
                Panel::Network(_) => self.network.update(cx, |view, cx| view.locate(title, fallback, cx)),
                Panel::Preference(_) => self.preferences.update(cx, |view, cx| view.locate(title, fallback, cx)),
                Panel::Core(_) | Panel::Backup(_) | Panel::Runtime => {}
            }
        } else {
            self.search.target = Some(match entry.key {
                "settings.sections.proxyControl.actions.uninstallService" => "settings.sections.system.toggles.tunMode",
                key => key,
            });
            self.search.reveal.set(true);
            cx.focus_view(&self.search.input, window);
        }
        cx.notify();
    }

    fn on_search_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.search.results.len();
        match event.keystroke.key.as_str() {
            "escape" if self.search.target.is_some() => self.restore_results(window, cx),
            "escape" => self.clear_search(window, cx),
            "enter" if count > 0 => self.locate(self.search.selected, window, cx),
            key @ ("up" | "down") if count > 0 => {
                self.search.selected = (self.search.selected + if key == "up" { count - 1 } else { 1 }) % count;
                self.search.target = None;
                self.search.scroll.scroll_to_item(self.search.selected);
                cx.notify();
            }
            _ => return,
        }
        cx.stop_propagation();
        window.prevent_default();
    }

    pub(super) fn on_page_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" && self.search.target.is_some() {
            self.restore_results(window, cx);
            cx.stop_propagation();
        }
    }

    pub(super) fn header(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let focused = self.search.input.focus_handle(cx).is_focused(window);
        let searching = !self.search.query.trim().is_empty();
        let floating = focused || !self.search.query.is_empty();
        let fg = cx.theme().foreground;
        let accent = cx.theme().primary;
        let label = self.search.placeholder.clone();
        let available = window.viewport_size().width - px(crate::ui::caption::WIDTH);
        let compact = available < px(645.);
        let show_links = !searching || available >= px(980.);
        let show_back = self.search.target.is_some();
        let narrow_search = compact && show_links;
        let width = if narrow_search {
            154.
        } else if compact && show_back {
            135.
        } else {
            206.
        };
        let field = kit::row()
            .id("settings-query")
            .gap_0()
            .size_full()
            .rounded(px(4.))
            .px(px(13.))
            .border_1()
            .border_color(fg.opacity(0.23))
            .when(focused, |d| d.border_2().border_color(accent).px(px(12.)))
            .capture_key_down(cx.listener(Self::on_search_key))
            .child(
                Input::new(&self.search.input)
                    .appearance(false)
                    .bordered(false)
                    .p_0()
                    .h(px(35.))
                    .text_size(px(16.)),
            )
            .on_click(cx.listener(|this, _, window, cx| cx.focus_view(&this.search.input, window)));
        // Borders are drawn over children, so the label sits beside the field to cover its border.
        let field = kit::row()
            .relative()
            .w(px(width))
            .min_w(px(100.))
            .h(px(38.))
            .child(field)
            .child(
                div()
                    .absolute()
                    .text_color(if focused { accent } else { cx.theme().muted_foreground })
                    .when_else(
                        floating,
                        |d| {
                            d.left(px(11.))
                                .top(px(-9.))
                                .px(px(4.))
                                .bg(cx.theme().sidebar)
                                .text_size(px(style::TEXT_SM))
                                .line_height(px(18.))
                        },
                        |d| {
                            d.left(px(11.))
                                .right(px(9.))
                                .truncate()
                                .text_size(px(if narrow_search { style::TEXT_MD } else { 16. }))
                                .line_height(px(24.))
                        },
                    )
                    .child(label),
            );
        kit::row()
            .min_w_0()
            .gap(px(8.))
            .child(field)
            .when(searching, |d| {
                d.child(
                    kit::icon_button("settings-clear", "CloseRounded", t!("settings.search.clear"), cx)
                        .on_click(cx.listener(|this, _, window, cx| this.clear_search(window, cx))),
                )
            })
            .when(show_back, |d| {
                d.child(
                    kit::button(
                        "settings-back",
                        if compact {
                            gpui::SharedString::from("↩")
                        } else {
                            t!("settings.search.back")
                        },
                    )
                    .ghost()
                    .text_color(accent)
                    .on_click(cx.listener(|this, _, window, cx| this.restore_results(window, cx))),
                )
            })
            .when(show_links, |d| d.child(self.core.update(cx, |core, cx| core.links(cx))))
    }

    pub(super) fn results(&self, cx: &Context<Self>) -> impl IntoElement {
        let accent = cx.theme().primary;
        let hover = cx.theme().foreground.opacity(0.06);
        let secondary = cx.theme().muted_foreground;
        let focus = accent.opacity(0.2);
        let area = div()
            .id("settings-results")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.search.scroll)
            .py(px(18.))
            .pl(px(10.))
            .pr(px(18.))
            .when(self.search.results.is_empty(), |d| {
                d.child(div().p(px(16.)).child(t!("settings.search.empty")))
            })
            .children(self.search.results.iter().enumerate().map(|(i, entry)| {
                kit::column()
                    .id(("settings-result", i))
                    .gap_0()
                    .h(px(72.))
                    .justify_center()
                    .px(px(16.))
                    .focusable()
                    .tab_stop(true)
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .focus_visible(move |s| s.bg(focus))
                    .when(i == self.search.selected, |d| d.bg(accent.opacity(0.12)))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(16.))
                            .line_height(px(24.))
                            .child(entry.title.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(14.))
                            .line_height(px(20.))
                            .text_color(secondary)
                            .child(entry.path.clone()),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| this.locate(i, window, cx)))
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                        match event.keystroke.key.as_str() {
                            "escape" => {
                                this.restore_results(window, cx);
                                cx.stop_propagation();
                            }
                            key @ ("enter" | "up" | "down") => {
                                this.search.selected = i;
                                this.on_search_key(event, window, cx);
                                // Rows hold no focus handle to move to, so the arrows continue
                                // from the search field instead of repeating from this row.
                                if key != "enter" {
                                    cx.focus_view(&this.search.input, window);
                                }
                            }
                            _ => {}
                        }
                    }))
            }));
        kit::scroll_frame(area, &self.search.scroll).size_full()
    }
}
