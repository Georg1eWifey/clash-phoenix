//! The problem that stops the app from working, shown below the header of every page.
//! Settings leaves it out, because it holds the controls that repair it.

use super::{
    Snapshot,
    kit::{button, column, error, notice, row, run, tr},
    style::icon,
};
use crate::{cmd, desktop};
use gpui::{
    App, AppContext as _, Context, Entity, FontWeight, Global, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, WeakEntity, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
};

const TEXT_SIZE: gpui::Pixels = px(13.);

#[derive(Default)]
pub(super) struct Problem {
    text: Option<String>,
    /// The core is not running, so starting it again may solve the problem.
    stopped: bool,
    hidden: bool,
    retrying: bool,
    failed_at: Option<String>,
    expanded: bool,
}

struct Current(WeakEntity<Problem>);

impl Global for Current {}

/// The strip for the shared page frame. It draws nothing while there is no problem.
pub(super) fn strip(cx: &App) -> Option<Entity<Problem>> {
    cx.try_global::<Current>()?.0.upgrade()
}

/// Whether the strip is already telling the user that the core is not running.
pub(super) fn core_stopped(cx: &App) -> bool {
    strip(cx).is_some_and(|problem| {
        let problem = problem.read(cx);
        problem.stopped && problem.visible()
    })
}

impl Problem {
    pub(super) fn new(cx: &mut App) -> Entity<Self> {
        let problem = cx.new(|_| Self::default());
        cx.set_global(Current(problem.downgrade()));
        problem
    }

    pub(super) const fn visible(&self) -> bool {
        self.text.is_some() && !self.hidden
    }

    pub(super) fn sync(&mut self, snapshot: &Snapshot, hidden: bool, cx: &mut Context<Self>) {
        let state = &snapshot.state;
        self.text = snapshot.failure.clone().or_else(|| {
            state.service_needs_attention.then(|| {
                state
                    .service_unavailable_reason
                    .clone()
                    .unwrap_or_else(|| tr("layout.components.serviceMigration.title", "Service needs attention"))
            })
        });
        self.text.take_if(|_| !snapshot.ready);
        self.stopped = snapshot.failure.is_some() && !snapshot.running();
        self.hidden = hidden;
        if !self.stopped {
            self.failed_at = None;
        }
        if self.text.is_none() {
            self.expanded = false;
        }
        cx.notify();
    }

    fn retry(&mut self, cx: &mut Context<Self>) {
        if self.retrying {
            return;
        }
        self.retrying = true;
        run(cx, async { Ok(cmd::retry_core_start().await?) }, |view, result, _| {
            view.retrying = false;
            match result {
                Ok(()) => notice(tr(
                    "settings.feedback.notifications.clash.restartSuccess",
                    "Clash Core Restarted",
                )),
                // The strip shows a recorded failure. Any other would go unseen.
                Err(err)
                    if cmd::get_core_startup_error().is_some_and(|failure| failure.detail() == err.to_string()) =>
                {
                    view.failed_at = Some(chrono::Local::now().format("%H:%M:%S").to_string());
                }
                Err(err) => error(err),
            }
        });
        cx.notify();
    }
}

impl Render for Problem {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(text) = self.text.clone().filter(|_| self.visible()) else {
            return div();
        };
        let narrow = window.viewport_size().width < px(700.);
        let line = SharedString::from(text.replace(['\r', '\n'], " "));
        let style = window.text_style().to_run(line.len());
        let length = window.text_system().shape_line(line, TEXT_SIZE, &[style], None).width;
        // Two lines hold a little less than twice their width, because words wrap whole.
        let long = length > px(if narrow { 600. } else { 950. });

        let danger = cx.theme().danger;
        let title = self.stopped.then(|| match &self.failed_at {
            Some(time) => format!(
                "{}  ·  {time}",
                tr("settings.feedback.errors.clash.startFailed", "Failed to start the core")
            ),
            None => tr("home.components.systemInfo.badges.notRunning", "Core Not Running"),
        });
        let message = column()
            .flex_1()
            .min_w_0()
            .max_w(px(760.))
            .gap(px(2.))
            .text_size(TEXT_SIZE)
            .line_height(px(19.))
            .children(title.map(|title| div().font_weight(FontWeight::SEMIBOLD).child(title)))
            .child(
                div()
                    .id("problem-text")
                    .text_color(cx.theme().foreground.opacity(0.85))
                    .map(|d| {
                        if self.expanded {
                            d.max_h(px(152.)).overflow_y_scroll()
                        } else {
                            d.line_clamp(2).text_ellipsis()
                        }
                    })
                    .child(text),
            )
            .when(long, |d| {
                let label = if self.expanded {
                    tr("shared.actions.hideDetails", "Hide Details")
                } else {
                    tr("shared.actions.showDetails", "Show Details")
                };
                d.child(
                    row().child(
                        Button::new("problem-details")
                            .link()
                            .xsmall()
                            .p_0()
                            .label(label)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.expanded = !view.expanded;
                                cx.notify();
                            })),
                    ),
                )
            });
        let actions = row()
            .flex_shrink_0()
            .when(self.stopped, |d| {
                d.child(
                    button("retry-core", tr("shared.actions.retry", "Retry"))
                        .primary()
                        .loading(self.retrying)
                        .disabled(self.retrying)
                        .on_click(cx.listener(|view, _, _, cx| view.retry(cx))),
                )
            })
            .child(
                button("repair", tr("settings.page.title", "Settings"))
                    .on_click(|_, _, _| desktop::open_core_settings()),
            );
        let lead = row()
            .flex_1()
            .min_w_0()
            .items_start()
            .gap(px(10.))
            .child(div().pt(px(1.)).child(icon("triangle-alert", 16., danger)))
            .child(message);
        let strip = div()
            .flex()
            .w_full()
            .flex_shrink_0()
            .px(px(20.))
            .py(px(10.))
            .bg(danger.opacity(0.09))
            .border_b_1()
            .border_color(danger.opacity(0.25));
        if narrow {
            strip
                .flex_col()
                .gap(px(8.))
                .child(div().flex().w_full().child(lead))
                // Start where the text does.
                .child(actions.pl(px(26.)))
        } else {
            strip
                .items_center()
                .justify_between()
                .gap(px(16.))
                .child(lead)
                .child(actions)
        }
    }
}
