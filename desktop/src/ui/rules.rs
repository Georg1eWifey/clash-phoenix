mod book;
mod edit;
mod tester;

use super::{
    kit::{button, column, empty, error, muted, notice, page, row, run, tr},
    search::{Filter, Search},
};
use crate::{cmd, core::handle::Handle};
use book::Builder;
pub(super) use book::RuleBook;
use gpui::{
    AppContext as _, ClipboardItem, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    ScrollStrategy, StatefulInteractiveElement as _, Styled as _, UniformListScrollHandle, Window, div,
    prelude::FluentBuilder as _, px, uniform_list,
};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::{ActiveTheme as _, Disableable as _, button::ButtonVariants as _};
use phoenix_mihomo::models::RuleProvider;
use std::{ops::Range, sync::Arc};
use tokio::sync::OnceCell;

/// The largest index a literal search may scan within an input frame.
const INLINE_SEARCH_BYTES: usize = 8 * 1024 * 1024;

/// A single immutable set is shared by Home and Rules for each core configuration.
/// Replacing the source detaches older in-flight reads from the new configuration.
#[derive(Default, Clone)]
pub(super) struct RuleSource(Arc<OnceCell<Arc<RuleBook>>>);

impl RuleSource {
    pub(super) async fn load(&self) -> anyhow::Result<Arc<RuleBook>> {
        self.0
            .get_or_try_init(|| async {
                let mut book = Builder::default();
                Handle::mihomo().read_rules(|rule| book.push(rule)).await?;
                Ok::<_, anyhow::Error>(Arc::new(book.finish()))
            })
            .await
            .cloned()
    }
}

pub(super) fn rule_switch(
    id: impl Into<gpui::ElementId>,
    checked: bool,
    enabled: bool,
    cx: &gpui::App,
    action: impl Fn(&bool, &mut Window, &mut gpui::App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    let label = if checked {
        tr("rules.page.turnOff", "Turn off rule")
    } else {
        tr("rules.page.turnOn", "Turn on rule")
    };
    super::kit::toggle(id, checked, enabled, cx, action)
        .role(gpui::Role::Button)
        .aria_label(label.clone())
        .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(label.clone()).build(window, cx))
        .focus_visible(|style| style.opacity(1.).border_2().border_color(cx.theme().ring))
}

pub(super) struct Rules {
    book: Arc<RuleBook>,
    sources: Arc<Vec<RuleProvider>>,
    provider_error: Option<String>,
    loading_providers: bool,
    providers: bool,
    tester: tester::Tester,
    edits: Option<Arc<edit::Edits>>,
    edit_error: Option<String>,
    note_rule: Option<String>,
    note_input: Entity<InputState>,
    saving: bool,
    off: bool,
    search: Entity<Search>,
    filter: Filter,
    visible: Option<Vec<u32>>,
    scroll: UniformListScrollHandle,
    wheel: super::wheel::Wheel,
    request: u64,
    filter_seq: u64,
    loading: bool,
    updating: bool,
    failed: Option<String>,
}

impl Rules {
    pub(super) fn focus_search(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |search, cx| search.focus(window, cx));
    }

    pub(super) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| Search::new(window, cx));
        cx.subscribe(&search, |this, _, filter: &Filter, cx| {
            if matches!((&this.filter, filter), (Filter::All, Filter::All)) {
                return;
            }
            this.filter = filter.clone();
            this.filter_rows(cx);
        })
        .detach();
        let note_input = cx.new(|cx| InputState::new(window, cx).placeholder(tr("rules.page.note", "Rule note")));
        cx.subscribe(&note_input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.save_note(cx);
            }
        })
        .detach();
        Self {
            tester: tester::Tester::new(window, cx),
            edits: None,
            edit_error: None,
            note_rule: None,
            note_input,
            saving: false,
            off: false,
            book: Arc::default(),
            sources: Arc::default(),
            provider_error: None,
            loading_providers: false,
            providers: false,
            search,
            filter: Filter::All,
            visible: None,
            scroll: UniformListScrollHandle::new(),
            wheel: Default::default(),
            request: 0,
            filter_seq: 0,
            loading: false,
            updating: false,
            failed: None,
        }
    }

    pub(super) fn invalidate(&mut self, cx: &mut Context<Self>) {
        self.request = self.request.wrapping_add(1);
        self.filter_seq = self.filter_seq.wrapping_add(1);
        self.stop_test();
        self.edits = None;
        self.note_rule = None;
        self.edit_error = None;
        self.book = Arc::default();
        self.sources = Arc::default();
        self.visible = None;
        self.provider_error = None;
        self.failed = None;
        self.loading = true;
        self.loading_providers = true;
        cx.notify();
    }

    fn install_book(&mut self, book: Arc<RuleBook>, cx: &mut Context<Self>) {
        self.loading = false;
        self.failed = None;
        if !Arc::ptr_eq(&self.book, &book) {
            self.book = book;
            self.load_edits(cx);
            if !self.providers {
                self.visible = None;
                self.filter_rows(cx);
            }
        }
    }

    pub(super) fn refresh(&mut self, source: RuleSource, cx: &mut Context<Self>) {
        self.request = self.request.wrapping_add(1);
        let request = self.request;
        if let Some(book) = source.0.get() {
            self.install_book(Arc::clone(book), cx);
        } else {
            self.loading = true;
            run(cx, async move { source.load().await }, move |this, result, cx| {
                if this.request != request {
                    return;
                }
                match result {
                    Ok(book) => this.install_book(book, cx),
                    Err(err) => {
                        this.loading = false;
                        this.failed = Some(format!("{err:#}"));
                    }
                }
            });
        }
        // A slow or failed provider request must never hold the main rule list back.
        self.loading_providers = true;
        run(
            cx,
            async {
                let reply = Handle::mihomo().get_rule_providers().await?;
                let mut sources: Vec<_> = reply.providers.into_values().collect();
                sources.sort_by(|a, b| a.name.cmp(&b.name));
                Ok(sources)
            },
            move |this, result, cx| {
                if this.request != request {
                    return;
                }
                this.loading_providers = false;
                match result {
                    Ok(sources) => {
                        this.sources = Arc::new(sources);
                        this.provider_error = None;
                        if this.providers {
                            this.visible = None;
                            this.filter_rows(cx);
                        }
                    }
                    Err(err) => this.provider_error = Some(format!("{err:#}")),
                }
            },
        );
        cx.notify();
    }

    fn filter_rows(&mut self, cx: &mut Context<Self>) {
        self.filter_seq = self.filter_seq.wrapping_add(1);
        let seq = self.filter_seq;
        let filter = self.filter.clone();
        let book = Arc::clone(&self.book);
        let sources = Arc::clone(&self.sources);
        let providers = self.providers;
        let edits = self.edits.clone();
        let off = self.off;
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        if matches!(filter, Filter::All) || (off && !providers && edits.is_none()) {
            self.visible = None;
            cx.notify();
            return;
        }
        // A bounded literal scan can finish in this same input frame. Larger
        // indexes and patterns with unpredictable cost stay off the UI thread.
        if !providers
            && !off
            && edits
                .as_ref()
                .is_none_or(|edits| edits.snapshot.metadata.notes.is_empty())
            && matches!(
                &filter,
                Filter::Plain {
                    case_sensitive: false,
                    ..
                }
            )
            && book.index_bytes() <= INLINE_SEARCH_BYTES
        {
            self.visible = Some(book.search(&filter));
            cx.notify();
            return;
        }
        run(
            cx,
            async move {
                Ok(tokio::task::spawn_blocking(move || {
                    if providers {
                        (0..)
                            .zip(sources.iter())
                            .filter(|(_, p)| filter.matches(&p.name))
                            .map(|(i, _)| i)
                            .collect::<Vec<u32>>()
                    } else if let Some(edits) = edits {
                        edits.search(&book, off, &filter)
                    } else {
                        book.search(&filter)
                    }
                })
                .await?)
            },
            move |this, result, _| {
                if this.filter_seq != seq {
                    return;
                }
                match result {
                    Ok(indices) => this.visible = Some(indices),
                    Err(err) => error(err),
                }
            },
        );
    }

    fn update(&mut self, names: Vec<String>, cx: &mut Context<Self>) {
        if self.updating || names.is_empty() {
            return;
        }
        self.updating = true;
        run(
            cx,
            async move {
                let mut failures = Vec::new();
                for name in names {
                    if let Err(err) = Handle::mihomo().update_rule_provider(&name).await {
                        failures.push(format!("{name} · {err}"));
                    }
                }
                cmd::sync_runtime_providers();
                anyhow::ensure!(failures.is_empty(), "{}", failures.join("\n"));
                Ok(())
            },
            |view, result, _| {
                view.updating = false;
                match result {
                    Ok(()) => notice(tr(
                        "rules.feedback.notifications.provider.allUpdated",
                        "Rule providers updated",
                    )),
                    Err(err) => error(err),
                }
                Handle::refresh_clash();
            },
        );
        cx.notify();
    }

    fn render_row(&self, i: usize, cx: &Context<Self>) -> Option<gpui::AnyElement> {
        let index = match &self.visible {
            Some(indices) => *indices.get(i)? as usize,
            None => i,
        };
        let base = row()
            .h(px(61.))
            .w_full()
            .px(px(16.))
            .border_b_1()
            .border_color(cx.theme().foreground.alpha(0.06));
        if self.providers {
            let provider = self.sources.get(index)?;
            let name = provider.name.clone();
            return Some(
                base.h(px(56.))
                    .child(
                        column()
                            .flex_1()
                            .min_w_0()
                            .gap_0()
                            .child(div().truncate().child(name.clone()))
                            .child(
                                muted(
                                    format!(
                                        "{}  ·  {}  ·  {}",
                                        provider.behavior.as_str(),
                                        provider.format.as_str(),
                                        provider.updated_at
                                    ),
                                    cx,
                                )
                                .truncate(),
                            ),
                    )
                    .child(muted(
                        format!("{} {}", provider.rule_count, tr("rules.page.title", "Rules")),
                        cx,
                    ))
                    .child(
                        button(("provider", index), tr("rules.page.provider.actions.update", "Update"))
                            .disabled(self.updating)
                            .on_click(cx.listener(move |view, _, _, cx| view.update(vec![name.clone()], cx))),
                    )
                    .into_any_element(),
            );
        }
        if self.off {
            let text = self.disabled().get(index)?.clone();
            let note = self.edits.as_ref()?.note(&text);
            return Some(
                base.id(("off-rule", index))
                    .cursor_pointer()
                    .child(
                        column()
                            .min_w_0()
                            .flex_1()
                            .gap_0()
                            .child(div().truncate().child(text.clone()))
                            .when_some(note, |d, n| d.child(muted(n.clone(), cx).truncate())),
                    )
                    .child(self.edit_actions(index, &text, cx))
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                        notice(tr("shared.feedback.notifications.copied", "Rule copied"));
                    })
                    .into_any_element(),
            );
        }
        let rule = self.book.get(index)?;
        let kind = rule.kind.to_owned();
        let raw = self
            .edits
            .as_ref()
            .and_then(|edits| edits.snapshot.rules().get(index)?.as_str());
        let note = raw.and_then(|text| self.edits.as_ref()?.note(text));
        let text = raw.map_or_else(|| format!("{kind},{},{}", rule.payload, rule.proxy), str::to_owned);
        let hover = cx.theme().muted;
        let t = cx.theme();
        let colors = [t.primary, t.secondary, t.info, t.warning, t.success];
        let color = match rule.proxy {
            "DIRECT" => t.foreground,
            "REJECT" | "REJECT-DROP" => t.danger,
            other => colors[other.encode_utf16().map(usize::from).sum::<usize>() % colors.len()],
        };
        Some(
            base.id(("rule", index))
                .group("rule")
                .when(
                    self.edits
                        .as_ref()
                        .is_some_and(|edits| !edits.snapshot.metadata.notes.is_empty()),
                    |d| d.h(px(78.)),
                )
                .when(self.tester.highlight == Some(index), |d| d.bg(t.primary.alpha(0.18)))
                .items_start()
                .py(px(4.))
                .gap(px(8.))
                .cursor_pointer()
                .hover(move |style| style.bg(hover))
                .child(
                    muted(format!("{}", index + 1), cx)
                        .min_w(px(30.))
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_size(px(14.))
                        .line_height(px(28.))
                        .text_center(),
                )
                .child(
                    column()
                        .flex_1()
                        .min_w_0()
                        .gap_0()
                        .child(div().line_height(px(28.)).truncate().child(if rule.payload.is_empty() {
                            "-".to_owned()
                        } else {
                            rule.payload.to_owned()
                        }))
                        .child(
                            row()
                                .gap(px(8.))
                                .text_size(px(14.))
                                .line_height(px(22.))
                                .child(div().min_w_0().truncate().text_color(t.muted_foreground).child(kind))
                                .child(
                                    div()
                                        .truncate()
                                        .text_color(color)
                                        .child(crate::ui::kit::name(rule.proxy.to_owned())),
                                ),
                        )
                        .when_some(note, |d, n| {
                            d.child(muted(n.clone(), cx).line_height(px(17.)).truncate())
                        }),
                )
                .when_some(raw, |r, text| r.child(self.edit_actions(index, text, cx)))
                .on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                    notice(tr("shared.feedback.notifications.copied", "Rule copied"));
                })
                .into_any_element(),
        )
    }
}

impl Render for Rules {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.visible.as_ref().map_or_else(
            || {
                if self.providers {
                    self.sources.len()
                } else if self.off {
                    self.disabled().len()
                } else {
                    self.book.len()
                }
            },
            Vec::len,
        );
        let toggle = if self.providers {
            tr("shared.actions.close", "Close")
        } else {
            tr("rules.page.provider.trigger", "Rule provider")
        };
        let actions = row()
            .when(
                !self.sources.is_empty() || self.providers || self.provider_error.is_some(),
                |d| {
                    d.child(
                        button("toggle-provider", toggle.to_uppercase())
                            .primary()
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.stop_test();
                                view.tester.open = false;
                                view.note_rule = None;
                                view.providers = !view.providers;
                                view.visible = None;
                                view.filter_rows(cx);
                            })),
                    )
                },
            )
            .when(self.providers, |d| {
                d.child(
                    button(
                        "update-rules",
                        tr("rules.page.provider.actions.updateAll", "Update all"),
                    )
                    .loading(self.updating)
                    .disabled(self.updating || self.sources.is_empty())
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.update(view.sources.iter().map(|p| p.name.clone()).collect(), cx);
                    })),
                )
            });
        let (loading, failure) = if self.providers {
            (self.loading_providers, self.provider_error.as_ref())
        } else {
            (self.loading, self.failed.as_ref())
        };
        let section = column()
            .size_full()
            .gap_0()
            .relative()
            .when_some(
                self.provider_error.as_deref().filter(|_| self.providers && count > 0),
                |body, message| body.child(muted(message.to_owned(), cx).p_3()),
            )
            .child(self.render_tools(cx))
            .when_else(
                count == 0,
                |d| {
                    d.child(div().flex_1().min_h_0().child(if loading {
                        column()
                            .size_full()
                            .items_center()
                            .justify_center()
                            .child(muted(tr("shared.statuses.loading", "Loading…"), cx))
                    } else if let Some(message) = failure {
                        column()
                            .size_full()
                            .items_center()
                            .justify_center()
                            .p_4()
                            .child(muted(message.clone(), cx).line_clamp(3))
                            .child(
                                button("retry-rules", tr("shared.actions.retry", "Retry"))
                                    .on_click(|_, _, _| Handle::refresh_clash()),
                            )
                    } else {
                        empty(cx)
                    }))
                },
                |d| {
                    d.child(
                        uniform_list(
                            "rules-list",
                            count,
                            cx.processor(|view, range: Range<usize>, _, cx| {
                                range.filter_map(|i| view.render_row(i, cx)).collect()
                            }),
                        )
                        .track_scroll(&self.scroll)
                        .on_scroll(self.wheel.listener(&self.scroll.0.borrow().base_handle, cx))
                        .flex_1()
                        .w_full(),
                    )
                },
            )
            .when(
                count > 0 && self.scroll.0.borrow().base_handle.offset().y < px(-100.),
                |d| {
                    d.child(
                        div().absolute().bottom_4().right_4().child(
                            button("top", "↑")
                                .primary()
                                .tooltip("Scroll to top")
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
                                    cx.notify();
                                })),
                        ),
                    )
                },
            );
        let title = if self.providers {
            tr("rules.page.provider.dialogTitle", "Rule providers")
        } else {
            tr("rules.page.title", "Rules")
        };
        page(title, actions, section, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use phoenix_mihomo::{
        RuleRef,
        models::{Rule, RuleType},
    };

    /// Replays the ordinary filter on the same materialized rule set as the original UI.
    #[test]
    #[ignore = "release performance comparison"]
    fn filter_throughput() {
        use std::{hint::black_box, time::Instant};
        let queries = [
            "zzverified-end",
            "site042",
            "site000013",
            "site0812",
            "not-present",
            "site09",
            "EXAMPLE",
            "site065432",
        ];
        let mut rules: Vec<Rule> = (0..100_000)
            .map(|i| Rule {
                rule_type: RuleType::DomainSuffix,
                payload: format!("site{i:06}.example.invalid"),
                proxy: if i % 2 == 0 { "Work" } else { "Media" }.to_owned(),
            })
            .collect();
        rules.push(Rule {
            rule_type: RuleType::Domain,
            payload: "zzverified-end.example.invalid".to_owned(),
            proxy: "Work".into(),
        });
        rules.push(Rule {
            rule_type: RuleType::Match,
            payload: String::new(),
            proxy: "DIRECT".to_owned(),
        });
        let start = Instant::now();
        let mut book = Builder::default();
        for rule in &rules {
            book.push(RuleRef {
                rule_type: rule.rule_type.clone(),
                payload: rule.payload.as_str().into(),
                proxy: rule.proxy.as_str().into(),
            })
            .unwrap();
        }
        let book = book.finish();
        println!("Index initialization took {:?}", start.elapsed());
        for pass in 0..7 {
            let mut counts = [0; 8];
            let start = Instant::now();
            for _ in 0..10 {
                for (i, query) in queries.iter().enumerate() {
                    let filter = Filter::Plain {
                        query: query.to_lowercase(),
                        case_sensitive: false,
                    };
                    let found = black_box(book.search(black_box(&filter)));
                    counts[i] = found.len();
                }
            }
            let us = start.elapsed().as_micros();
            assert_eq!(counts, [1, 1000, 1, 100, 0, 10000, 100001, 1]);
            println!("pass {pass} filter_us {us}");
        }
    }
}
