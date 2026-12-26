//! The download speed test on a node card.
use crate::ui::locale::t;
use crate::ui::style;

use super::{ProxiesPage, model::Member};
use crate::{
    feat::{latency::Target, speed_test},
    ui::{format::speed as rate, kit},
};
use gpui::{
    Context, Div, InteractiveElement as _, MouseButton, ParentElement as _, Stateful, StatefulInteractiveElement as _,
    Styled as _, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{ActiveTheme as _, h_flex, tooltip::Tooltip};
use tokio::task::AbortHandle;

/// The card width from which the speed is written next to the button.
const ROOM_FOR_RATE: f32 = 190.;

pub(super) enum Speed {
    /// `None` until the first bytes arrive, also while another node's test has to end first.
    Running {
        so_far: Option<u64>,
        task: AbortHandle,
    },
    Measured(u64),
    Failed(String),
}

impl Speed {
    fn is_run(&self, id: tokio::task::Id) -> bool {
        matches!(self, Self::Running { task, .. } if task.id() == id)
    }
}

impl ProxiesPage {
    pub(super) fn cancel_speed_tests(&mut self) {
        self.speeds.retain(|_, speed| {
            if let Speed::Running { task, .. } = speed {
                task.abort();
                return false;
            }
            true
        });
    }

    /// Starts a test of this node, or stops the one that is running.
    fn toggle_speed_test(&mut self, node: &Target, cx: &mut Context<Self>) {
        self.nodes.repaint(cx);
        if let Some(Speed::Running { task, .. }) = self.speeds.get(node) {
            task.abort();
            self.speeds.remove(node);
            return;
        }
        let node = node.clone();
        let (tx, rx) = async_channel::unbounded();
        let request = tokio::spawn({
            let node = node.clone();
            async move {
                speed_test::run(&node, move |speed| {
                    let _ = tx.try_send(speed);
                })
                .await
            }
        });
        let run = request.id();
        self.speeds.insert(
            node.clone(),
            Speed::Running {
                so_far: None,
                task: request.abort_handle(),
            },
        );
        cx.spawn(async move |this, cx| {
            while let Ok(speed) = rx.recv().await {
                let shown = this.update(cx, |view, cx| {
                    if let Some(Speed::Running { task, so_far }) = view.speeds.get_mut(&node)
                        && task.id() == run
                    {
                        *so_far = Some(speed);
                        view.nodes.repaint(cx);
                    }
                });
                if shown.is_err() {
                    return;
                }
            }
            let result = request.await;
            let _ = this.update(cx, |view, cx| {
                // Stopped tests are gone from the map, and a newer one has another id.
                if !view.speeds.get(&node).is_some_and(|speed| speed.is_run(run)) {
                    return;
                }
                let speed = match result {
                    Ok(Ok(speed)) => Speed::Measured(speed),
                    Ok(Err(error)) => {
                        kit::error(format!("{}: {error:#}", node.name));
                        Speed::Failed(format!("{error:#}"))
                    }
                    Err(error) => Speed::Failed(error.to_string()),
                };
                view.speeds.insert(node, speed);
                view.nodes.repaint(cx);
            });
        })
        .detach();
    }

    pub(super) fn render_speed(&self, member: Member<'_>, columns: usize, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let enabled = self.verge.as_ref().and_then(|verge| verge.enable_speed_test) == Some(true);
        if !enabled || member.is_group() {
            return None;
        }
        let node = Target::of(member)?;
        let theme = cx.theme();
        let speed = self.speeds.get(&node);
        let (text, color, tip) = match speed {
            None => (None, theme.muted_foreground, t!("proxies.page.tooltips.speedTest")),
            Some(Speed::Running { so_far, .. }) => (
                so_far.map(rate),
                theme.primary,
                t!("proxies.page.tooltips.stopSpeedTest"),
            ),
            Some(Speed::Measured(speed)) => (Some(rate(*speed)), theme.success, t!("proxies.page.tooltips.speedTest")),
            Some(Speed::Failed(reason)) => (None, theme.danger, reason.clone().into()),
        };
        // Beside the latency, the speed would push the name out of a narrow card.
        let (text, tip) = match text {
            Some(rate) if self.last_width / (columns.max(1) as f32) < ROOM_FOR_RATE => {
                (None, format!("{rate} · {tip}").into())
            }
            text => (text, tip),
        };
        let running = matches!(speed, Some(Speed::Running { .. }));
        Some(
            h_flex()
                .id("speed")
                .flex_shrink_0()
                .gap(px(4.))
                .mr(px(4.))
                .px(px(5.))
                .py(px(3.))
                .rounded(px(5.))
                .text_size(px(style::TEXT_XS))
                .text_color(color)
                .cursor_pointer()
                .hover(|style| style.bg(theme.primary.opacity(0.16)))
                .child(if running {
                    kit::spinner(color).size(px(12.))
                } else {
                    kit::material("SpeedOutlined", 14., color)
                })
                .when_some(text, |this, text| this.child(div().whitespace_nowrap().child(text)))
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.toggle_speed_test(&node, cx);
                })),
        )
    }
}
