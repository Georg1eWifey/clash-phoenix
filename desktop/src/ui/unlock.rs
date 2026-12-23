use super::kit::{column, error, material, muted, page, row, run, tr};
use crate::{
    cmd::{self, UnlockItem},
    utils::dirs,
};
use gpui::{
    Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    scroll::ScrollableElement as _,
};
use phoenix_logging::{Type, logging};
use std::collections::HashSet;

pub(super) struct Unlock {
    items: Vec<UnlockItem>,
    loading: bool,
    checking: HashSet<String>,
    batch: bool,
    cache: tokio::sync::watch::Sender<Option<Vec<UnlockItem>>>,
}

fn status_text(status: &str) -> String {
    let key = match status {
        "Pending" => "pending",
        "Yes" => "yes",
        "No" => "no",
        "Failed" => "failed",
        "Risky" => "risky",
        "Completed" => "completed",
        "Disallowed ISP" => "disallowedIsp",
        "Originals Only" => "originalsOnly",
        "No (IP Banned By Disney+)" => "noDisney",
        "Unsupported Country/Region" => "unsupportedRegion",
        "Failed (Network Connection)" => "failedNetwork",
        _ => return status.to_string(),
    };
    tr(&format!("tests.statuses.test.{key}"), status)
}

fn merge_cached(items: &mut [UnlockItem], cached: Vec<UnlockItem>) {
    for result in cached {
        if result.status != "Pending"
            && let Some(current) = items
                .iter_mut()
                .find(|i| i.name.eq_ignore_ascii_case(result.name.trim()))
        {
            current.status = result.status;
            current.region = result.region;
            current.check_time = result.check_time;
        }
    }
}

impl Unlock {
    pub(super) fn new(cx: &mut Context<Self>) -> Self {
        let mut items = cmd::get_unlock_items();
        items.sort_by(|a, b| a.name.cmp(&b.name));
        run(
            cx,
            async {
                let path = dirs::app_home_dir()?.join("media-results.json");
                let bytes = tokio::fs::read(path).await?;
                Ok(serde_json::from_slice::<Vec<UnlockItem>>(&bytes)?)
            },
            |this, result, _| {
                if let Ok(cached) = result {
                    merge_cached(&mut this.items, cached);
                }
                this.loading = false;
            },
        );
        let (cache, mut updates) = tokio::sync::watch::channel::<Option<Vec<UnlockItem>>>(None);
        tokio::spawn(async move {
            let Ok(home) = dirs::app_home_dir() else {
                return;
            };
            let path = home.join("media-results.json");
            while updates.changed().await.is_ok() {
                let Ok(data) = serde_json::to_vec(&*updates.borrow_and_update()) else {
                    continue;
                };
                if let Err(err) = tokio::fs::write(&path, data).await {
                    logging!(warn, Type::File, "Could not cache media check results: {err}");
                }
            }
        });
        Self {
            items,
            loading: true,
            checking: HashSet::new(),
            batch: false,
            cache,
        }
    }

    fn apply(&mut self, item: UnlockItem) {
        self.checking.remove(&item.name);
        if let Some(existing) = self.items.iter_mut().find(|i| i.name == item.name) {
            *existing = item;
        }
    }

    fn check(&mut self, name: String, cx: &mut Context<Self>) {
        if self.loading || self.batch || !self.checking.insert(name.clone()) {
            return;
        }
        let target = name.clone();
        run(
            cx,
            async move { cmd::check_media_unlock_item(target).await.map_err(anyhow::Error::msg) },
            move |this, result, _| {
                this.checking.remove(&name);
                match result {
                    Ok(item) => {
                        this.apply(item);
                        let _ = this.cache.send(Some(this.items.clone()));
                    }
                    Err(err) => error(err),
                }
            },
        );
        cx.notify();
    }

    fn check_all(&mut self, cx: &mut Context<Self>) {
        if self.loading || self.batch || !self.checking.is_empty() {
            return;
        }
        self.batch = true;
        self.checking.extend(self.items.iter().map(|i| i.name.clone()));
        let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
        let check = tokio::spawn(cmd::check_media_unlock(sender));
        cx.spawn(async move |this, cx| {
            while let Some(item) = receiver.recv().await {
                if this
                    .update(cx, |view, cx| {
                        view.apply(item);
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
            }
            let result = check.await;
            let _ = this.update(cx, |view, cx| {
                view.batch = false;
                view.checking.clear();
                match result {
                    Ok(Ok(_)) => {
                        let _ = view.cache.send(Some(view.items.clone()));
                    }
                    Ok(Err(err)) => error(err),
                    Err(err) => error(err),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Unlock {
    fn item(&self, i: usize, item: &UnlockItem, cx: &Context<Self>) -> gpui::Div {
        let t = cx.theme();
        let primary = t.primary;
        let (symbol, color) = match item.status.as_str() {
            "Yes" => ("CheckCircleOutlined", Some(t.success)),
            "No" => ("CancelOutlined", Some(t.danger)),
            "Pending" => ("PendingOutlined", None),
            "Completed" => ("HelpOutlined", Some(t.info)),
            "Soon" | "Risky" => ("AccessTimeOutlined", Some(t.warning)),
            status
                if status.contains("Failed")
                    || matches!(status, "Blocked" | "Disallowed ISP" | "Unsupported Country/Region") =>
            {
                ("HelpOutlined", Some(t.danger))
            }
            _ => ("HelpOutlined", None),
        };
        let name = item.name.clone();
        let outline = t.border;
        let on_badge = color.map_or_else(|| t.foreground.opacity(0.7), |color| super::style::on_color(color, cx));
        let badge = row()
            .gap(px(4.))
            .h(px(24.))
            .rounded_full()
            .pl(px(4.))
            .pr(px(8.))
            .bg(color.unwrap_or_else(|| t.foreground.opacity(0.08)))
            .text_size(px(13.))
            .line_height(px(18.))
            .when(color.is_some(), |d| {
                d.text_color(on_badge).font_weight(FontWeight::BOLD)
            })
            .child(material(symbol, 18., on_badge))
            .child(div().truncate().child(status_text(&item.status)));
        let button = Button::new(("media-check", i))
            .ghost()
            .small()
            .p_0()
            .size(px(32.))
            .rounded_full()
            .border_1()
            .border_color(primary.opacity(0.5))
            .disabled(self.loading || self.batch || self.checking.contains(&name))
            .loading(self.checking.contains(&name))
            .child(material("RefreshRounded", 24., primary))
            .tooltip(tr("tests.components.item.actions.test", "Test"))
            .on_click(cx.listener(move |view, _, _, cx| view.check(name.clone(), cx)));
        column()
            .flex_1()
            .min_w_0()
            .gap_0()
            .h(px(104.))
            .rounded(px(12.))
            .bg(t.background)
            .border_1()
            .border_l_4()
            .border_color(outline)
            .when_some(color, |d, c| d.border_color(c.opacity(0.6)))
            .hover(move |d| d.bg(primary.opacity(0.05)))
            .child(
                column()
                    .flex_1()
                    .p(px(10.))
                    .gap_0()
                    .child(
                        row()
                            .justify_between()
                            .h(px(32.))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(item.name.clone()),
                            )
                            .child(button),
                    )
                    .child(row().child(badge).when_some(item.region.clone(), |d, region| {
                        d.child(
                            div()
                                .rounded_full()
                                .border_1()
                                .border_color(primary)
                                .text_size(px(13.))
                                .text_color(primary)
                                .px_2()
                                .truncate()
                                .child(crate::ui::kit::name(region)),
                        )
                    })),
            )
            .child(
                muted(item.check_time.clone().unwrap_or_else(|| "-- --".to_string()), cx)
                    .mx(px(8.))
                    .pr(px(4.))
                    .h(px(22.))
                    .border_t_1()
                    .border_color(t.foreground.opacity(0.18))
                    .text_right()
                    .text_size(px(11.))
                    .line_height(px(20.)),
            )
    }
}

impl Render for Unlock {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let cols = if window.viewport_size().width >= px(900.) {
            3
        } else if window.viewport_size().width >= px(650.) {
            2
        } else {
            1
        };
        let caption = if self.batch {
            tr("tests.unlock.page.actions.testing", "Testing…")
        } else {
            tr("tests.page.actions.testAll", "Test all")
        };
        let actions = Button::new("check-all")
            .primary()
            .small()
            .h(px(31.))
            .rounded(px(4.))
            .px(px(10.))
            .child(
                row()
                    .gap(px(8.))
                    .text_size(px(13.))
                    .child(material("RefreshRounded", 18., cx.theme().primary_foreground))
                    .child(caption.to_uppercase()),
            )
            .loading(self.batch)
            .disabled(self.loading || !self.checking.is_empty())
            .on_click(cx.listener(|view, _, _, cx| view.check_all(cx)));
        let body = div().size_full().overflow_y_scrollbar().child(
            column().pl(px(10.)).pr(px(18.)).py(px(10.)).gap(px(10.)).children(
                self.items.chunks(cols).enumerate().map(|(n, chunk)| {
                    row()
                        .gap(px(12.))
                        .flex_shrink_0()
                        .children(
                            chunk
                                .iter()
                                .enumerate()
                                .map(|(i, item)| self.item(n * cols + i, item, cx)),
                        )
                        .children((chunk.len()..cols).map(|_| div().flex_1().min_w_0()))
                }),
            ),
        );
        page(tr("tests.unlock.page.title", "Unlock Test"), actions, body, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restores_only_known_results_and_keeps_the_canonical_name() {
        let mut items = vec![UnlockItem::pending("Example")];
        merge_cached(
            &mut items,
            vec![
                UnlockItem::checked(" example ", "Yes", None),
                UnlockItem::pending("Example"),
                UnlockItem::checked("Removed", "No", None),
            ],
        );
        assert_eq!((&*items[0].name, &*items[0].status), ("Example", "Yes"));
        assert_eq!(items.len(), 1);
    }
}
