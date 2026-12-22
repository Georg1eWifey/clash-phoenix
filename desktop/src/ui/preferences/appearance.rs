use std::sync::Arc;

use gpui::{
    Context, Div, ImageSource, IntoElement as _, ParentElement as _, Styled as _, div, img,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{ActiveTheme as _, Disableable as _, IconName, Sizable as _, button::ButtonVariants as _};

use crate::ui::kit;

use super::{
    Preferences,
    fields::{Choice, Toggle},
    general::icon_button,
    model::{HOME_CARD_DEFS, TrayIconKind, display_file_name, is_default_menu_order, nav_item_label},
    widgets::{list_item, row, section},
};

impl Preferences {
    pub(super) fn render_layout(&self, cx: &Context<Self>) -> Div {
        kit::column()
            .gap_4()
            .child(self.display_section(cx))
            .child(self.navigation_section(cx))
            .child(self.home_cards_section(cx))
            .child(self.tray_section(cx))
    }

    fn display_section(&self, cx: &Context<Self>) -> Div {
        section(
            kit::tr("settings.components.verge.layout.title", "Layout Setting"),
            None,
            cx,
        )
        .child(row(
            kit::tr("settings.components.verge.layout.fields.trafficGraph", "Traffic Graph"),
            None,
            self.switch(Toggle::TrafficGraph, cx),
            cx,
        ))
        .child(row(
            kit::tr("settings.components.verge.layout.fields.memoryUsage", "Core Usage"),
            None,
            self.switch(Toggle::MemoryUsage, cx),
            cx,
        ))
        .child(row(
            kit::tr(
                "settings.components.verge.layout.fields.pauseRenderTrafficStatsOnBlur",
                "Pause rendering traffic statistics when blurred",
            ),
            None,
            self.switch(Toggle::PauseOnBlur, cx),
            cx,
        ))
        .child(row(
            kit::tr(
                "settings.components.verge.layout.fields.proxyGroupIcon",
                "Proxy Group Icon",
            ),
            None,
            self.switch(Toggle::GroupIcon, cx),
            cx,
        ))
        .child(self.hover_settings(cx))
        .child(row(
            kit::tr(
                "settings.components.verge.layout.fields.toastPosition",
                "Toast Position",
            ),
            None,
            self.select(Choice::NoticePosition, 140.),
            cx,
        ))
    }

    fn navigation_section(&self, cx: &Context<Self>) -> Div {
        let len = self.draft.menu_order.len();
        let pending = self.is_pending("menu_order");
        let items: Vec<_> = self
            .draft
            .menu_order
            .iter()
            .enumerate()
            .map(|(ix, path)| {
                list_item(
                    vec![
                        kit::muted(format!("{}", ix + 1), cx).w(px(16.)).into_any_element(),
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(nav_item_label(path))
                            .into_any_element(),
                        icon_button(("nav-up", ix), IconName::ArrowUp, ix == 0 || pending)
                            .on_click(cx.listener(move |this, _, _, cx| this.move_menu_item(ix, true, cx)))
                            .into_any_element(),
                        icon_button(("nav-down", ix), IconName::ArrowDown, ix + 1 == len || pending)
                            .on_click(cx.listener(move |this, _, _, cx| this.move_menu_item(ix, false, cx)))
                            .into_any_element(),
                    ],
                    cx,
                )
                .py(px(2.))
            })
            .collect();

        section(kit::tr("settings.page.sections.navigation", "Navigation"), None, cx)
            .child(row(
                kit::tr(
                    "settings.components.verge.layout.fields.collapseNavBar",
                    "Collapse Navigation Bar",
                ),
                None,
                self.switch(Toggle::CollapseNavbar, cx),
                cx,
            ))
            .child(row(
                kit::tr("settings.components.verge.layout.fields.navIcon", "Nav Icon"),
                None,
                self.select(Choice::MenuIcon, 140.),
                cx,
            ))
            .child(
                kit::column()
                    .gap_1()
                    .py_2()
                    .border_t_1()
                    .border_color(cx.theme().border.opacity(0.7))
                    .child(
                        kit::row()
                            .justify_between()
                            .child(div().child(kit::tr("settings.page.fields.menuOrder", "Navigation Order")))
                            .child(
                                kit::button(
                                    "nav-reset",
                                    kit::tr("shared.actions.resetToDefault", "Reset to Default"),
                                )
                                .ghost()
                                .disabled(!self.loaded || pending || is_default_menu_order(&self.draft.menu_order))
                                .on_click(cx.listener(|this, _, _, cx| this.reset_menu_order(cx))),
                            ),
                    )
                    .children(items),
            )
    }

    fn home_cards_section(&self, cx: &Context<Self>) -> Div {
        let pending = self.is_pending("home_cards");
        let cards = HOME_CARD_DEFS.iter().map(|def| {
            let visible = self.draft.home_card_visible(def.key, def.default_visible);
            let key = def.key;
            row(
                kit::tr(def.label_key, def.fallback),
                None,
                gpui_component::switch::Switch::new(gpui::SharedString::from(format!("home-card-{key}")))
                    .small()
                    .checked(visible)
                    .disabled(!self.loaded || pending)
                    .on_change(cx.listener(move |this, checked: &bool, _, cx| this.set_home_card(key, *checked, cx))),
                cx,
            )
        });
        section(kit::tr("home.page.settings.title", "Home Settings"), None, cx).children(cards)
    }

    fn tray_section(&self, cx: &Context<Self>) -> Div {
        let mut section = section(kit::tr("settings.page.sections.tray", "Tray"), None, cx);
        #[cfg(target_os = "macos")]
        {
            section = section
                .child(row(
                    kit::tr("settings.components.verge.layout.fields.trayIcon", "Tray Icon"),
                    None,
                    self.segmented(Choice::TrayIcon, cx),
                    cx,
                ))
                .child(row(
                    kit::tr(
                        "settings.components.verge.layout.fields.enableTraySpeed",
                        "Enable Tray Speed",
                    ),
                    None,
                    self.switch(Toggle::TraySpeed, cx),
                    cx,
                ));
        }
        section = section
            .child(row(
                kit::tr(
                    "settings.components.verge.layout.fields.proxyGroupsDisplayMode",
                    "Proxy Groups Display Mode",
                ),
                None,
                self.select(Choice::TrayProxyGroups, 140.),
                cx,
            ))
            .child(row(
                kit::tr(
                    "settings.components.verge.layout.fields.showOutboundModesInline",
                    "Show Outbound Modes Inline",
                ),
                None,
                self.switch(Toggle::TrayInlineModes, cx),
                cx,
            ));
        for (kind, label_key, fallback) in [
            (
                TrayIconKind::Common,
                "settings.components.verge.layout.fields.commonTrayIcon",
                "Common Tray Icon",
            ),
            (
                TrayIconKind::SysProxy,
                "settings.components.verge.layout.fields.systemProxyTrayIcon",
                "System Proxy Tray Icon",
            ),
            (
                TrayIconKind::Tun,
                "settings.components.verge.layout.fields.tunTrayIcon",
                "Tun Tray Icon",
            ),
        ] {
            section = section.child(self.tray_icon_row(kind, kit::tr(label_key, fallback), cx));
        }
        section
    }

    fn tray_icon_row(&self, kind: TrayIconKind, label: String, cx: &Context<Self>) -> Div {
        let enabled = self.draft.tray_icon_enabled(kind);
        let path = self.icon_paths.get(kind).map(str::to_owned);
        let busy = self.icon_busy == Some(kind);
        let pending = self.is_pending(kind.patch_key());
        let preview = path.clone().filter(|_| enabled).map(|path| {
            img(ImageSource::from(Arc::<std::path::Path>::from(
                std::path::PathBuf::from(path).as_path(),
            )))
            .size(px(20.))
            .flex_shrink_0()
        });
        let description = path.as_deref().filter(|_| enabled).map(display_file_name);
        let control = kit::row()
            .when_some(preview, |el, image| el.child(image))
            .child(if enabled {
                kit::button(
                    gpui::SharedString::from(format!("tray-icon-clear-{}", kind.as_str())),
                    kit::tr("shared.actions.clear", "Clear"),
                )
                .disabled(!self.loaded || pending)
                .on_click(cx.listener(move |this, _, _, cx| this.set_tray_icon_flag(kind, false, cx)))
            } else {
                kit::button(
                    gpui::SharedString::from(format!("tray-icon-browse-{}", kind.as_str())),
                    kit::tr("settings.components.verge.basic.actions.browse", "Browse"),
                )
                .loading(busy)
                .disabled(!self.loaded || self.icon_busy.is_some() || pending)
                .on_click(cx.listener(move |this, _, _, cx| this.browse_tray_icon(kind, cx)))
            });
        row(label, description, control, cx)
    }
}
