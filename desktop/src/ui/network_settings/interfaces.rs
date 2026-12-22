use gpui::{
    ClipboardItem, Context, Div, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _,
};
use gpui_component::{ActiveTheme as _, Disableable as _};

use crate::ui::kit::{self, tr};

use super::NetworkSettings;
use super::widgets::{
    Tone, banner, card_title, ghost_button, mono_badge, segmented_frame, segmented_item, setting_row, status_pill,
};

#[derive(Default)]
pub(super) struct State {
    ipv6: bool,
}

fn copyable(id: (&'static str, usize), text: String, cx: &Context<NetworkSettings>) -> impl IntoElement {
    div()
        .id(id)
        .cursor_pointer()
        .child(mono_badge(text.clone(), cx))
        .on_click(move |_, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
            kit::notice(tr("shared.feedback.notifications.common.copySuccess", "Copy Success"));
        })
}

impl NetworkSettings {
    pub(super) fn render_interfaces(&self, cx: &Context<Self>) -> Div {
        let ipv6 = self.interfaces.ipv6;
        let families = segmented_frame(cx)
            .child(
                segmented_item(("interfaces-family", 0usize), "IPv4", !ipv6, false).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.interfaces.ipv6 = false;
                        cx.notify();
                    },
                )),
            )
            .child(
                segmented_item(("interfaces-family", 1usize), "IPv6", ipv6, false).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.interfaces.ipv6 = true;
                        cx.notify();
                    },
                )),
            );
        let header = card_title(
            tr("settings.modals.networkInterface.title", "Network Interface"),
            Some("Click an address to copy it.".into()),
            Some(
                kit::row()
                    .child(families)
                    .child(
                        ghost_button("interfaces-refresh", tr("shared.actions.refresh", "Refresh"))
                            .loading(self.loading)
                            .disabled(self.loading)
                            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                    )
                    .into_any_element(),
            ),
            cx,
        );
        let mut card = kit::card(cx).child(header);
        if !self.snap.hostname.is_empty() {
            card = card.child(setting_row(
                "Hostname",
                None,
                mono_badge(self.snap.hostname.clone(), cx),
                cx,
            ));
        }
        if let Some(error) = &self.snap.interfaces_error {
            card = card.child(banner(Tone::Danger, None, error.clone(), None, cx));
        }
        if self.snap.interfaces.is_empty() {
            return card.child(kit::muted("No network interfaces found.", cx));
        }
        let mut index = 0usize;
        let items: Vec<Div> = self
            .snap
            .interfaces
            .iter()
            .map(|interface| {
                let addresses: Vec<_> = interface
                    .addr
                    .iter()
                    .map(|address| address.ip())
                    .filter(|address| address.is_ipv6() == ipv6)
                    .map(|ip| {
                        index += 1;
                        copyable(("interfaces-ip", index), ip.to_string(), cx)
                    })
                    .collect();
                let mut item = kit::column()
                    .gap_1()
                    .py_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        kit::row()
                            .child(div().text_sm().child(interface.name.clone()))
                            .when_some(interface.mac_addr.clone().filter(|mac| !mac.is_empty()), |row, mac| {
                                let label = tr("settings.modals.networkInterface.fields.macAddress", "MAC Address");
                                row.child(status_pill(format!("{label} {mac}"), Tone::Neutral, cx))
                            }),
                    );
                item = if addresses.is_empty() {
                    item.child(kit::muted("No addresses", cx))
                } else {
                    item.child(kit::row().flex_wrap().gap_1().children(addresses))
                };
                item
            })
            .collect();
        card.children(items)
    }
}
