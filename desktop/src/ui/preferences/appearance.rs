use gpui::{Context, Div, IntoElement as _, ParentElement as _, SharedString, Styled as _, div, img, px};
use gpui_component::{Disableable as _, Sizable as _};
use std::path::PathBuf;

use super::{
    Preferences,
    fields::{self, TRAY_ICONS, TrayIcon},
    general::move_buttons,
    model::{self, NAV_ITEMS},
    widgets::{list, list_item, reset_button, row, section},
};
use crate::ui::{
    home_cards::HOME_CARDS,
    kit,
    locale::{t, tr_dynamic},
};
use gpui::prelude::FluentBuilder as _;

impl Preferences {
    pub(super) fn render_layout(&self, cx: &Context<Self>) -> Div {
        kit::column()
            .gap_4()
            .child(
                section(t!("settings.components.verge.layout.title"), None, cx)
                    .children(self.rows(fields::DISPLAY, cx)),
            )
            .child(
                section(t!("settings.page.sections.navigation"), None, cx)
                    .children(self.rows(fields::NAVIGATION, cx))
                    .child(self.menu_order_list(cx)),
            )
            .child(self.home_cards_section(cx))
            .child(
                section(t!("settings.page.sections.tray"), None, cx)
                    .children(self.rows(fields::TRAY, cx))
                    .children(TRAY_ICONS.map(|icon| self.tray_icon_row(icon, cx))),
            )
    }

    fn menu_order_list(&self, cx: &Context<Self>) -> Div {
        let order = self.menu_order();
        let pending = self.is_pending("menu_order");
        let reset = reset_button("nav-reset")
            .disabled(!self.loaded || pending || model::is_default_menu_order(&order))
            .on_click(cx.listener(|this, _, _, cx| this.set_menu_order(&NAV_ITEMS.map(|(path, _)| path), cx)));
        let items = order.iter().enumerate().map(|(ix, route)| {
            let label = NAV_ITEMS
                .iter()
                .find(|(path, _)| path == route)
                .map(|(_, label)| tr_dynamic(label));
            let [up, down] = move_buttons("nav", ix, order.len(), cx).map(|b| b.when(pending, |b| b.disabled(true)));
            list_item(
                vec![
                    kit::muted((ix + 1).to_string(), cx).w(px(16.)).into_any_element(),
                    div().flex_1().min_w_0().truncate().children(label).into_any_element(),
                    up.on_click(cx.listener(move |this, _, _, cx| this.move_menu_item(ix, true, cx)))
                        .into_any_element(),
                    down.on_click(cx.listener(move |this, _, _, cx| this.move_menu_item(ix, false, cx)))
                        .into_any_element(),
                ],
                cx,
            )
            .py(px(2.))
        });
        list(cx)
            .gap_1()
            .pb_2()
            .child(
                kit::row()
                    .justify_between()
                    .child(t!("settings.page.fields.menuOrder"))
                    .child(reset),
            )
            .children(items)
    }

    fn home_cards_section(&self, cx: &Context<Self>) -> Div {
        let pending = self.is_pending("home_cards");
        let cards = HOME_CARDS.into_iter().map(|(card, label, default)| {
            let switch = gpui_component::switch::Switch::new(SharedString::from(format!("home-card-{card}")))
                .small()
                .checked(model::home_card_visible(self.draft(), card, default))
                .disabled(!self.loaded || pending)
                .on_change(cx.listener(move |this, checked: &bool, _, cx| this.set_home_card(card, *checked, cx)));
            row(tr_dynamic(label), None, switch, cx)
        });
        section(t!("home.page.settings.title"), None, cx).children(cards)
    }

    fn tray_icon_row(&self, icon: TrayIcon, cx: &Context<Self>) -> Div {
        let custom = icon.custom.value(self.draft());
        let path = self.icon_paths.get(icon.name).filter(|_| custom);
        let blocked = !self.loaded || self.is_pending(icon.custom.key);
        let id = |action: &str| SharedString::from(format!("tray-icon-{action}-{}", icon.name));
        let button = if custom {
            kit::button(id("clear"), t!("shared.actions.clear"))
                .disabled(blocked)
                .on_click(cx.listener(move |this, _, _, cx| this.set_toggle(icon.custom, false, cx)))
        } else {
            let picking = self.jobs.icon.busy();
            kit::button(id("browse"), t!("settings.components.verge.basic.actions.browse"))
                .disabled(blocked || picking)
                .when(picking && self.icon_target == icon.name, kit::loading_button)
                .on_click(cx.listener(move |this, _, _, cx| this.browse_tray_icon(icon, cx)))
        };
        let preview = path.map(|path| img(PathBuf::from(path)).size(px(20.)).flex_shrink_0());
        row(
            tr_dynamic(icon.title),
            path.map(|path| model::display_file_name(path).into()),
            kit::row().children(preview).child(button),
            cx,
        )
    }
}
