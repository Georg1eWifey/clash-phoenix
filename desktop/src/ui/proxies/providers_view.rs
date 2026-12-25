use super::ProxiesPage;
use super::views::micro_tag;
use crate::ui::format::{expiry_date, provider_bytes, provider_time};
use crate::ui::kit;
use crate::ui::locale::t;
use crate::ui::style;
use gpui::{
    Context, Div, FontWeight, ParentElement as _, SharedString, Styled as _, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, button::ButtonVariants as _, h_flex,
    progress::Progress, v_flex,
};
use phoenix_mihomo::proxy_view::{ProxyProviderVehicleType, ProxyProviderView};

const fn vehicle_label(vehicle: ProxyProviderVehicleType) -> &'static str {
    match vehicle {
        ProxyProviderVehicleType::Http => "HTTP",
        ProxyProviderVehicleType::File => "File",
        ProxyProviderVehicleType::Inline => "Inline",
    }
}

impl ProxiesPage {
    pub(super) fn render_providers_modal(&self, window: &mut gpui::Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let providers = self
            .proxy_view
            .as_ref()
            .map_or(&[][..], |view| view.providers.as_slice());
        let now = chrono::Utc::now();
        let body = kit::column()
            .gap_2()
            .when(providers.is_empty(), |d| {
                d.child(kit::muted(t!("proxies.feedback.notifications.provider.none"), cx))
            })
            .children(
                providers
                    .iter()
                    .enumerate()
                    .map(|(index, provider)| self.render_provider_card(index, provider, now, cx)),
            );
        let footer = kit::row()
            .child(
                kit::button("providers-update-all", t!("proxies.page.provider.actions.updateAll"))
                    .primary()
                    .disabled(providers.is_empty() || self.providers_job.busy())
                    .when_else(self.providers_job.busy(), kit::loading_button, |button| {
                        button.icon(Icon::new(IconName::RefreshCw))
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.update_all_providers(cx))),
            )
            .child(
                kit::button("providers-footer-close", t!("shared.actions.close"))
                    .ghost()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.providers_open = false;
                        cx.notify();
                    })),
            );
        kit::modal_frame(
            kit::Modal {
                id: "providers",
                focus: &self.modal_focus,
                title: format!("{} ({})", t!("proxies.page.provider.title"), providers.len()).into(),
                width: 560.,
                busy: false,
            },
            body,
            footer,
            false,
            cx.listener(|this, _, _, cx| {
                this.providers_open = false;
                cx.notify();
            }),
            window,
            cx,
        )
    }
    fn render_provider_card(
        &self,
        index: usize,
        provider: &ProxyProviderView,
        now: chrono::DateTime<chrono::Utc>,
        cx: &Context<Self>,
    ) -> Div {
        let theme = cx.theme();
        let name = provider.name.as_str();
        let updating = self.providers_job.busy() || self.updating_providers.contains(name);
        let healthchecking = self.healthchecking_providers.contains(name);
        let updated_label = provider_time(provider.updated_at.as_deref(), now);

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
                        .text_size(px(style::TEXT_SM))
                        .text_color(theme.muted_foreground)
                        .child(format!("{} / {}", provider_bytes(used), provider_bytes(total)))
                        .child(format!(
                            "{}: {}",
                            t!("shared.labels.expireTime"),
                            expiry_date(sub.expire)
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
                                            .text_size(px(style::TEXT_MD))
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
                                    .text_size(px(style::TEXT_XS))
                                    .text_color(theme.muted_foreground)
                                    .child(format!("{}: {updated_label}", t!("shared.labels.updateAt"))),
                            ),
                    )
                    .when_some(sub_block, |this, block| this.child(block)),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap(px(4.))
                    .child(
                        if healthchecking {
                            kit::loading_icon_button(
                                ("provider-healthcheck", index),
                                t!("proxies.page.tooltips.delayCheck"),
                                26.,
                            )
                        } else {
                            kit::icon_button(
                                ("provider-healthcheck", index),
                                kit::ButtonIcon::Compact("NetworkCheckRounded", theme.foreground),
                                t!("proxies.page.tooltips.delayCheck"),
                                cx,
                            )
                            .disabled(updating)
                        }
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.healthcheck_provider(name_check.clone(), cx);
                        })),
                    )
                    .child(
                        if updating {
                            kit::loading_icon_button(
                                ("provider-update", index),
                                t!("proxies.page.provider.actions.update"),
                                26.,
                            )
                        } else {
                            kit::icon_button(
                                ("provider-update", index),
                                IconName::RefreshCw,
                                t!("proxies.page.provider.actions.update"),
                                cx,
                            )
                        }
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.update_provider(name_update.clone(), cx);
                        })),
                    ),
            )
    }
}
