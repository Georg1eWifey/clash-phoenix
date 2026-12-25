use gpui::{
    ClipboardItem, Context, Div, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, prelude::FluentBuilder as _,
};
use gpui_component::{ActiveTheme as _, button::ButtonVariants as _};

use super::NetworkSettings;
use super::widgets::{card_title, mono_badge, segments, setting, status_pill};
use crate::ui::{
    kit::{self, Tone},
    locale::t,
};

fn copyable(id: gpui::SharedString, text: String, cx: &Context<NetworkSettings>) -> impl IntoElement + use<> {
    div()
        .id(id)
        .cursor_pointer()
        .child(mono_badge(text.clone(), cx))
        .on_click(move |_, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
            kit::notice(t!("shared.feedback.notifications.common.copySuccess"));
        })
}

impl NetworkSettings {
    pub(super) fn render_interfaces(&self, cx: &Context<Self>) -> Div {
        let ipv6 = self.interfaces_ipv6;
        let families = segments(
            "interfaces-family",
            [(false, "IPv4"), (true, "IPv6")].map(|(family, name)| (family, name.into(), family == ipv6, false)),
            |view, family, _| view.interfaces_ipv6 = *family,
            cx,
        );
        let refresh = kit::button("interfaces-refresh", t!("shared.actions.refresh"))
            .ghost()
            .when(self.load.busy(), kit::loading_button)
            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx)));
        let snap = &self.snap;
        let error = snap.interfaces_error.clone();
        let interfaces = snap.interfaces.iter().enumerate().map(|(index, interface)| {
            let addresses: Vec<_> = interface
                .addr
                .iter()
                .map(|address| address.ip())
                .filter(|address| address.is_ipv6() == ipv6)
                .enumerate()
                .map(|(ip, address)| copyable(format!("interface-{index}-{ip}").into(), address.to_string(), cx))
                .collect();
            let mac = interface.mac_addr.as_ref().filter(|mac| !mac.is_empty()).map(|mac| {
                let label = t!("settings.modals.networkInterface.fields.macAddress");
                status_pill(format!("{label} {mac}"), Tone::Neutral, cx)
            });
            kit::column()
                .gap_1()
                .py_2()
                .border_t_1()
                .border_color(cx.theme().border)
                .child(
                    kit::row()
                        .child(div().text_sm().child(interface.name.clone()))
                        .children(mac),
                )
                .when(addresses.is_empty(), |item| item.child(kit::muted("No addresses", cx)))
                .child(kit::row().flex_wrap().gap_1().children(addresses))
        });
        kit::card(cx)
            .child(card_title(
                t!("settings.modals.networkInterface.title"),
                Some("Click an address to copy it.".into()),
                Some(kit::row().child(families).child(refresh).into_any_element()),
                cx,
            ))
            .when(!snap.hostname.is_empty(), |card| {
                card.child(setting("Hostname", None, mono_badge(snap.hostname.clone(), cx), cx))
            })
            .children(error.map(|error| kit::banner(Tone::Error, None, error, None, cx)))
            .when(snap.interfaces.is_empty(), |card| {
                card.child(kit::muted("No network interfaces found.", cx))
            })
            .children(interfaces)
    }
}
