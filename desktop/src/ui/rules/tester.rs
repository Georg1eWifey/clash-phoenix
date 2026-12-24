use super::{RuleBook, Rules};
use crate::{
    feat::rule_test::{self, Answer, Decision},
    ui::{
        kit::{button, column, muted, row, run, tr},
        search::Filter,
    },
};
use gpui::{
    AppContext as _, Context, Div, Entity, InteractiveElement as _, ParentElement as _, ScrollStrategy,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::tooltip::Tooltip;
use gpui_component::{
    ActiveTheme as _, Sizable as _,
    button::ButtonVariants as _,
    input::{Input, InputEvent, InputState},
};
use tokio::sync::oneshot;

pub(super) struct Tester {
    pub open: bool,
    input: Entity<InputState>,
    sequence: u64,
    cancel: Option<oneshot::Sender<()>>,
    result: Option<Result<(Answer, Option<usize>), String>>,
    pub highlight: Option<usize>,
}

impl Tester {
    pub fn new(window: &mut Window, cx: &mut Context<Rules>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(tr("rules.test.site", "Domain, URL or IP")));
        cx.subscribe(&input, |view, _, event: &InputEvent, cx| {
            match event {
                InputEvent::PressEnter { .. } => view.start_test(cx),
                InputEvent::Change => view.stop_test(),
                _ => return,
            }
            cx.notify();
        })
        .detach();
        Self {
            open: false,
            input,
            sequence: 0,
            cancel: None,
            result: None,
            highlight: None,
        }
    }
}

fn locate(book: &RuleBook, answer: &Answer) -> Option<usize> {
    let Decision::Matched { kind, payload } = &answer.decision else {
        return None;
    };
    (0..book.len()).find(|&index| {
        book.get(index)
            .is_some_and(|rule| rule.kind == kind && rule.payload == payload && rule.proxy == answer.policy)
    })
}

impl Rules {
    pub(in crate::ui) fn stop_test(&mut self) {
        self.tester.sequence = self.tester.sequence.wrapping_add(1);
        self.tester.cancel = None;
        self.tester.result = None;
        self.tester.highlight = None;
    }

    pub(super) fn toggle_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stop_test();
        self.tester.open = !self.tester.open;
        if self.tester.open {
            self.note_rule = None;
            cx.focus_view(&self.tester.input, window);
        }
        cx.notify();
    }

    fn start_test(&mut self, cx: &mut Context<Self>) {
        self.stop_test();
        let sequence = self.tester.sequence;
        let input = self.tester.input.read(cx).value().to_string();
        let book = std::sync::Arc::clone(&self.book);
        let (send, cancel) = oneshot::channel();
        self.tester.cancel = Some(send);
        let invalid = tr("rules.test.invalid", "Enter a domain, URL or IP with a valid port.");
        let timed_out = tr(
            "rules.test.timeout",
            "The core did not report a route within 10 seconds.",
        );
        run(
            cx,
            async move {
                let answer = tokio::select! {
                    _ = cancel => return Ok(None),
                    result = rule_test::test(&input, |name| book.counts.contains_key(name),invalid,timed_out) => result?,
                };
                let index = locate(&book, &answer);
                Ok(Some((answer, index)))
            },
            move |view, result, _| {
                if view.tester.sequence == sequence {
                    view.tester.cancel = None;
                    view.tester.result = result.map_err(|err| err.to_string()).transpose();
                }
            },
        );
        cx.notify();
    }

    fn show_match(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.off = false;
        self.tester.highlight = Some(index);
        self.filter = Filter::All;
        self.filter_rows(cx);
        self.search.update(cx, |search, cx| search.clear(window, cx));
        self.scroll.scroll_to_item_strict(index, ScrollStrategy::Top);
        cx.notify();
    }

    pub(super) fn render_tester(&self, cx: &Context<Self>) -> Div {
        let mut panel = column()
            .gap_1()
            .px_3()
            .pb_2()
            .flex_shrink_0()
            .child(
                row()
                    .child(div().flex_1().min_w_0().child(Input::new(&self.tester.input).small()))
                    .child(
                        button("run-test", tr("rules.test.run", "Test"))
                            .primary()
                            .loading(self.tester.cancel.is_some())
                            .on_click(cx.listener(|view, _, _, cx| view.start_test(cx))),
                    ),
            )
            .child(muted(
                tr(
                    "rules.test.hint",
                    "Briefly connects to the site as Clash Phoenix. Rules for other apps don’t apply.",
                ),
                cx,
            ));
        match &self.tester.result {
            None => {}
            Some(Err(message)) => {
                panel = panel.child(muted(message.clone(), cx).text_color(cx.theme().danger).line_clamp(2))
            }
            Some(Ok((answer, index))) => {
                let title = match &answer.decision {
                    Decision::Matched { kind, payload } => format!("{kind}  {payload}"),
                    Decision::NoMatch => tr("rules.test.none", "No rule matched"),
                    Decision::Bypass => {
                        tr("rules.test.bypass", "{{mode}} mode skips rules").replace("{{mode}}", &answer.policy)
                    }
                };
                let route = tr("rules.test.route", "Policy {{policy}}  →  Node {{node}}")
                    .replace("{{policy}}", &answer.policy)
                    .replace("{{node}}", answer.node.as_deref().unwrap_or("—"));
                let status = if answer.failed {
                    Some(tr("rules.test.failed", "The site could not be reached."))
                } else if matches!(answer.decision, Decision::Matched { .. })
                    && matches!(answer.node.as_deref(), Some("REJECT" | "REJECT-DROP"))
                {
                    Some(tr("rules.test.rejected", "The rule refused this connection."))
                } else {
                    None
                };
                panel = panel.child(
                    column()
                        .gap_0()
                        .rounded_md()
                        .bg(cx.theme().muted)
                        .px_2()
                        .py_1()
                        .child(
                            row()
                                .child(
                                    div()
                                        .id("rule-result")
                                        .min_w_0()
                                        .flex_1()
                                        .truncate()
                                        .child(title.clone())
                                        .tooltip(move |window, cx| Tooltip::new(title.clone()).build(window, cx)),
                                )
                                .when_some(*index, |r, i| {
                                    r.child(
                                        button("jump-to-rule", format!("#{}", i + 1))
                                            .small()
                                            .tooltip(tr("rules.test.show", "Show rule"))
                                            .on_click(
                                                cx.listener(move |view, _, window, cx| view.show_match(i, window, cx)),
                                            ),
                                    )
                                }),
                        )
                        .child(
                            muted(route.clone(), cx)
                                .id("rule-route")
                                .truncate()
                                .tooltip(move |window, cx| Tooltip::new(route.clone()).build(window, cx)),
                        )
                        .when_some(status, |d, text| {
                            d.child(muted(text, cx).text_color(cx.theme().danger).line_height(px(16.)))
                        }),
                );
            }
        }
        panel
    }
}
