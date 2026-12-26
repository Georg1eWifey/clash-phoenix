use super::{
    format,
    kit::{self, column, error, material, muted, page, row, run},
    locale::t,
    style,
};
use crate::{feat, utils::dirs};
use gpui::{
    App, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    ActiveTheme as _, Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    scroll::ScrollableElement as _,
    tooltip::Tooltip,
};
use phoenix_logging::{Type, logging};
use phoenix_media_unlock::UnlockItem;
use std::collections::HashSet;

pub(super) struct Unlock {
    items: Vec<UnlockItem>,
    loading: bool,
    checking: HashSet<String>,
    batch: bool,
    cache: tokio::sync::watch::Sender<Option<Vec<UnlockItem>>>,
}

fn status_text(status: &str) -> gpui::SharedString {
    match status {
        "Pending" => t!("tests.statuses.test.pending"),
        "Yes" => t!("tests.statuses.test.yes"),
        "No" => t!("tests.statuses.test.no"),
        "Failed" => t!("tests.statuses.test.failed"),
        "Risky" => t!("tests.statuses.test.risky"),
        "Completed" => t!("tests.statuses.test.completed"),
        "Disallowed ISP" => t!("tests.statuses.test.disallowedIsp"),
        "Originals Only" => t!("tests.statuses.test.originalsOnly"),
        "No (IP Banned By Disney+)" => t!("tests.statuses.test.noDisney"),
        "Unsupported Country/Region" => t!("tests.statuses.test.unsupportedRegion"),
        "Failed (Network Connection)" => t!("tests.statuses.test.failedNetwork"),
        _ => status.to_owned().into(),
    }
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
        let mut items = phoenix_media_unlock::default_unlock_items();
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
            async move { feat::check_media_unlock_item(&target).await },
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
        let check = tokio::spawn(feat::check_media_unlock(move |item| {
            let _ = sender.send(item);
        }));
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
                    Ok(Ok(())) => {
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

/// What a result means for the user, whatever reason its status text adds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    Available,
    Limited,
    Unavailable,
    Failed,
    Untested,
}

impl Outcome {
    fn of(status: &str) -> Self {
        match status {
            "Originals Only" | "Risky" | "Soon" => Self::Limited,
            "Blocked" | "Disallowed ISP" | "Unsupported Country/Region" => Self::Unavailable,
            // A reason may follow these words, as in "No (IP Banned By Netflix)".
            _ => match status.split(' ').next() {
                Some("Yes") => Self::Available,
                Some("No") => Self::Unavailable,
                Some("Failed") => Self::Failed,
                _ => Self::Untested,
            },
        }
    }

    fn mark(self, cx: &App) -> gpui::Svg {
        let t = cx.theme();
        let (symbol, color) = match self {
            Self::Available => ("CheckCircleOutlined", t.success),
            Self::Limited => ("WarningAmberRounded", t.warning),
            Self::Unavailable => ("CancelOutlined", t.danger),
            Self::Failed => ("ErrorOutlineRounded", t.warning),
            Self::Untested => ("PendingOutlined", t.muted_foreground),
        };
        material(symbol, 18., color)
    }
}

/// The time of a check made today, or the date of an older one.
fn checked_at<'a>(stamp: &'a str, today: &str) -> &'a str {
    match stamp.split_once(' ') {
        Some((date, time)) if date == today => time,
        Some((date, _)) => date,
        None => stamp,
    }
}

/// How a row uses the window width.
#[derive(Clone, Copy)]
struct Fit {
    stacked: bool,
    time: bool,
    panels: usize,
}

impl Fit {
    fn new(width: Pixels) -> Self {
        Self {
            stacked: width < px(700.),
            time: width >= px(900.),
            panels: if width >= px(1480.) { 2 } else { 1 },
        }
    }
}

impl Unlock {
    fn entry(&self, index: usize, item: &UnlockItem, fit: Fit, today: &str, cx: &Context<Self>) -> gpui::Div {
        let t = cx.theme();
        let outcome = Outcome::of(&item.status);
        let checking = self.checking.contains(&item.name);
        // Working services stay quiet, so the others stand out.
        let quiet = matches!(outcome, Outcome::Available | Outcome::Untested);
        let text = status_text(&item.status);
        let hint: gpui::SharedString = match &item.check_time {
            Some(time) => format!("{text}  ·  {time}").into(),
            None => text.clone(),
        };
        let title = div()
            .truncate()
            .text_size(px(14.))
            .line_height(px(20.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(item.name.clone());
        let status = div()
            .id(("unlock-status", index))
            .truncate()
            .text_size(px(style::TEXT_MD))
            .line_height(px(20.))
            .text_color(if quiet { t.muted_foreground } else { t.foreground })
            .child(text)
            .tooltip(move |window, cx| Tooltip::new(hint.clone()).build(window, cx));
        let region = item.region.as_deref().map(|region| {
            let code = region.find(|c: char| c.is_ascii_alphanumeric()).unwrap_or(region.len());
            let (flag, code) = region.split_at(code);
            row()
                .gap(px(6.))
                .when(!flag.is_empty(), |d| {
                    d.child(
                        div()
                            .text_size(px(style::TEXT_LG))
                            .child(super::kit::name(flag.to_owned())),
                    )
                })
                .child(code.to_owned())
        });
        let name = item.name.clone();
        let label = format!("{} {name}", t!("tests.components.item.actions.test"));
        let retest = Button::new(("media-check", index))
            .ghost()
            .small()
            .p_0()
            .size(px(28.))
            .flex_shrink_0()
            .rounded_full()
            .disabled(self.loading || self.batch || checking)
            .accessibility_label(label.clone())
            .tooltip(label)
            .map(|button| {
                if checking {
                    button.child(kit::spinner(t.muted_foreground).size_3p5())
                } else {
                    button.child(material("RefreshRounded", 18., t.muted_foreground))
                }
            })
            .on_click(cx.listener(move |view, _, _, cx| view.check(name.clone(), cx)));
        row()
            .h(px(if fit.stacked { 56. } else { 44. }))
            .flex_shrink_0()
            .pl(px(14.))
            .pr(px(8.))
            .gap(px(10.))
            .child(outcome.mark(cx))
            .map(|d| {
                if fit.stacked {
                    d.child(column().gap_0().flex_1().min_w_0().child(title).child(status))
                } else {
                    d.child(title.w(px(160.)).flex_shrink_0())
                        .child(div().flex_1().min_w_0().child(status))
                }
            })
            .child(
                div()
                    .w(px(60.))
                    .flex_shrink_0()
                    .text_size(px(13.))
                    .line_height(px(20.))
                    .children(region),
            )
            .when(fit.time, |d| {
                let time = item.check_time.as_deref().map(|time| checked_at(time, today));
                d.child(
                    muted(time.unwrap_or_default().to_owned(), cx)
                        .w(px(80.))
                        .flex_shrink_0()
                        .text_right(),
                )
            })
            .child(retest)
    }

    /// How many of the services tested so far work.
    fn summary(&self) -> Option<String> {
        let count = |keep: fn(Outcome) -> bool| self.items.iter().filter(|i| keep(Outcome::of(&i.status))).count();
        let total = count(|outcome| outcome != Outcome::Untested);
        (total > 0).then(|| {
            format::template(
                &t!("tests.unlock.page.summary"),
                &[
                    ("{{count}}", &count(|outcome| outcome == Outcome::Available).to_string()),
                    ("{{total}}", &total.to_string()),
                ],
            )
        })
    }
}

impl Render for Unlock {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let fit = Fit::new(window.viewport_size().width);
        let today = chrono::Local::now().format("%Y-%m-%d").to_string();
        let caption = if self.batch {
            t!("tests.unlock.page.actions.testing")
        } else {
            t!("tests.page.actions.testAll")
        };
        let actions = Button::new("check-all")
            .primary()
            .small()
            .accessibility_label(caption.clone())
            .h(px(31.))
            .rounded(px(4.))
            .px(px(10.))
            .disabled(self.loading || !self.checking.is_empty())
            .when(self.batch, kit::loading_button)
            .child(
                row()
                    .gap(px(8.))
                    .text_size(px(13.))
                    .when(!self.batch, |d| {
                        d.child(material("RefreshRounded", 18., cx.theme().primary_foreground))
                    })
                    .child(caption.to_uppercase()),
            )
            .on_click(cx.listener(|view, _, _, cx| view.check_all(cx)));
        let (surface, divider) = (cx.theme().background, cx.theme().foreground.opacity(0.06));
        let size = self.items.len().div_ceil(fit.panels).max(1);
        let panels = self.items.chunks(size).enumerate().map(|(n, items)| {
            column()
                .flex_1()
                .min_w_0()
                .gap_0()
                .rounded(px(style::RADIUS_MD))
                .bg(surface)
                .children(items.iter().enumerate().map(|(i, item)| {
                    self.entry(n * size + i, item, fit, &today, cx)
                        .when(i > 0, |d| d.border_t_1().border_color(divider))
                }))
        });
        let body = div().size_full().overflow_y_scrollbar().child(
            column()
                .pl(px(10.))
                .pr(px(18.))
                .py(px(10.))
                .gap(px(style::RADIUS_SM))
                .children(self.summary().map(|text| {
                    muted(text, cx)
                        .px(px(14.))
                        .text_size(px(style::TEXT_MD))
                        .line_height(px(20.))
                }))
                .child(row().items_start().gap(px(12.)).children(panels)),
        );
        page(t!("tests.unlock.page.title"), actions, body, cx)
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

    #[test]
    fn outcomes_ignore_the_reason_after_a_status() {
        for (status, outcome) in [
            ("Yes", Outcome::Available),
            ("No (IP Banned By Disney+)", Outcome::Unavailable),
            ("Unsupported Country/Region", Outcome::Unavailable),
            ("Originals Only", Outcome::Limited),
            ("Failed (Network Connection)", Outcome::Failed),
            ("Pending", Outcome::Untested),
        ] {
            assert_eq!(Outcome::of(status), outcome, "{status}");
        }
    }
}
