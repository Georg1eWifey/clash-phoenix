use super::ProxiesPage;
use super::model::{format_bytes, format_expire, format_relative_time};
use super::views::micro_tag;
use crate::ui::kit::tr;
use gpui::{
    Context, Div, FontWeight, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    progress::Progress,
    scroll::ScrollableElement as _,
    v_flex,
};
use phoenix_proxy_view::{ProxyProviderVehicleType, ProxyProviderView};

const fn vehicle_label(vehicle: ProxyProviderVehicleType) -> &'static str {
    match vehicle {
        ProxyProviderVehicleType::Http => "HTTP",
        ProxyProviderVehicleType::File => "File",
        ProxyProviderVehicleType::Inline => "Inline",
    }
}

impl ProxiesPage {
    pub(super) fn render_providers_modal(&self, cx: &Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let providers = self.proxy_view.as_ref().map_or(&[][..], |v| v.providers.as_slice());

        div()
            .id("providers-modal-backdrop")
            .absolute()
            .inset_0()
            .bg(theme.foreground.opacity(0.35))
            .flex()
            .items_center()
            .justify_center()
            .p(px(16.))
            .pt(px(crate::ui::caption::CLEARANCE.max(16.)))
            .on_click(cx.listener(|this, _, _, cx| {
                this.providers_open = false;
                cx.notify();
            }))
            .child(
                v_flex()
                    .id("providers-modal-dialog")
                    .w_full()
                    .max_w(px(560.))
                    .max_h(px(500.))
                    .rounded(px(12.))
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.popover)
                    .shadow_lg()
                    .overflow_hidden()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        h_flex()
                            .w_full()
                            .flex_shrink_0()
                            .px(px(16.))
                            .py(px(10.))
                            .justify_between()
                            .gap(px(8.))
                            .border_b_1()
                            .border_color(theme.border)
                            .child(
                                h_flex()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .text_size(px(15.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme.popover_foreground)
                                            .child(tr("proxies.page.provider.title", "Proxy Provider")),
                                    )
                                    .child(micro_tag(
                                        providers.len().to_string(),
                                        theme.muted_foreground,
                                        theme.muted,
                                        theme.border,
                                    )),
                            )
                            .child(
                                h_flex()
                                    .gap(px(6.))
                                    .child(
                                        Button::new("providers-update-all")
                                            .small()
                                            .primary()
                                            .icon(Icon::new(IconName::RefreshCw))
                                            .label(tr("proxies.page.provider.actions.updateAll", "Update All"))
                                            .loading(self.updating_all_providers)
                                            .disabled(providers.is_empty() || self.updating_all_providers)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.update_all_providers(cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("providers-close")
                                            .small()
                                            .ghost()
                                            .icon(Icon::new(IconName::Close))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.providers_open = false;
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .p(px(12.))
                            .overflow_y_scrollbar()
                            .child(
                                v_flex()
                                    .w_full()
                                    .gap(px(8.))
                                    .when(providers.is_empty(), |this| {
                                        this.child(
                                            div()
                                                .py(px(24.))
                                                .text_center()
                                                .text_size(px(13.))
                                                .text_color(theme.muted_foreground)
                                                .child(tr(
                                                    "proxies.feedback.notifications.provider.none",
                                                    "No providers available to update",
                                                )),
                                        )
                                    })
                                    .children(
                                        providers
                                            .iter()
                                            .enumerate()
                                            .map(|(ix, provider)| self.render_provider_card(ix, provider, cx)),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .flex_shrink_0()
                            .px(px(14.))
                            .py(px(10.))
                            .justify_end()
                            .border_t_1()
                            .border_color(theme.border)
                            .child(
                                Button::new("providers-footer-close")
                                    .small()
                                    .ghost()
                                    .label(tr("shared.actions.close", "Close"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.providers_open = false;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
    }

    fn render_provider_card(&self, index: usize, provider: &ProxyProviderView, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let name = provider.name.as_str();
        let updating = self.updating_all_providers || self.updating_providers.contains(name);
        let healthchecking = self.healthchecking_providers.contains(name);
        let updated_label = format_relative_time(provider.updated_at.as_deref());

        let name_update = name.to_owned();
        let name_check = name.to_owned();

        let sub_block = provider.subscription_info.as_ref().map(|sub| {
            let used = sub.upload.saturating_add(sub.download);
            let total = sub.total;
            let percent = if total > 0 {
                (((used as f64 / total as f64) * 100.0).min(100.0)) as f32
            } else {
                0.0
            };

            v_flex()
                .w_full()
                .gap(px(5.))
                .child(
                    h_flex()
                        .w_full()
                        .justify_between()
                        .text_size(px(12.))
                        .text_color(theme.muted_foreground)
                        .child(format!("{} / {}", format_bytes(used), format_bytes(total)))
                        .child(format!(
                            "{}: {}",
                            tr("shared.labels.expireTime", "Expire Time"),
                            format_expire(sub.expire)
                        )),
                )
                .when(total > 0, |this| {
                    this.child(
                        Progress::new(SharedString::from(format!("provider-progress-{index}")))
                            .xsmall()
                            .value(percent)
                            .color(if percent >= 90.0 {
                                theme.danger
                            } else if percent >= 75.0 {
                                theme.warning
                            } else {
                                theme.primary
                            }),
                    )
                })
        });

        h_flex()
            .w_full()
            .p(px(12.))
            .gap(px(10.))
            .rounded(px(10.))
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(6.))
                    .child(
                        h_flex()
                            .w_full()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                h_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(13.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme.foreground)
                                            .child(crate::ui::kit::name(name.to_owned())),
                                    )
                                    .child(micro_tag(
                                        provider.node_count.to_string(),
                                        theme.primary,
                                        theme.primary.opacity(0.10),
                                        theme.primary.opacity(0.30),
                                    ))
                                    .child(micro_tag(
                                        vehicle_label(provider.vehicle_type),
                                        theme.muted_foreground,
                                        theme.muted,
                                        theme.border,
                                    )),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(11.))
                                    .text_color(theme.muted_foreground)
                                    .child(format!(
                                        "{}: {updated_label}",
                                        tr("shared.labels.updateAt", "Update At")
                                    )),
                            ),
                    )
                    .when_some(sub_block, |this, block| this.child(block)),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap(px(4.))
                    .child(
                        Button::new(("provider-healthcheck", index))
                            .small()
                            .ghost()
                            .icon(Icon::empty().path(super::views::PING))
                            .tooltip(tr("proxies.page.tooltips.delayCheck", "Delay check"))
                            .loading(healthchecking)
                            .disabled(healthchecking || updating)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.healthcheck_provider(name_check.clone(), cx);
                            })),
                    )
                    .child(
                        Button::new(("provider-update", index))
                            .small()
                            .ghost()
                            .icon(Icon::new(IconName::RefreshCw))
                            .tooltip(tr("proxies.page.provider.actions.update", "Update"))
                            .loading(updating)
                            .disabled(updating)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.update_provider(name_update.clone(), cx);
                            })),
                    ),
            )
    }
}
