//! First-run and Settings dialog for importing profiles and settings from Clash Verge Rev.
use gpui::{
    App, AppContext as _, Context, FocusHandle, Focusable, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, ScrollHandle, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    ActiveTheme as _, Disableable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
};

use crate::{
    feat::{self, ClashVergeImportOptions, ClashVergeImportReport, ClashVergeSummary},
    ui::{
        caption, format,
        kit::{self, Tone},
        locale::t,
        style,
    },
};

pub(super) fn open(summary: ClashVergeSummary, first_run: bool, window: &mut Window, cx: &mut App) {
    if window.has_active_dialog(cx) {
        return;
    }
    let view = cx.new(|cx| VergeImportDialog::new(summary, first_run, cx));
    let focus_view = view.clone();
    window.open_dialog(cx, move |dialog, window, cx| {
        let importing = view.read(cx).importing;
        let available = window.viewport_size();
        let on_close_view = view.clone();
        let confirm = view.clone();
        dialog
            .centered()
            .entrance(gpui_component::dialog::DialogEntrance::Fade)
            .w(px(460.).min(available.width - px(40.)))
            .bg(cx.theme().background)
            .keyboard(!importing)
            .overlay_closable(!importing)
            .close_button(!importing)
            .title(
                div()
                    .text_size(px(18.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(t!("settings.modals.vergeImport.title")),
            )
            .child(view.clone())
            // Enter would close the dialog otherwise, and that counts as declining for good.
            .on_ok(move |_, window, cx| {
                confirm.update(cx, |this, cx| this.start_import(window, cx));
                false
            })
            .on_close(move |_, _, cx| {
                on_close_view.update(cx, |this, _| this.mark_dismissed());
            })
    });
    window.defer(cx, move |window, cx| {
        if window.has_active_dialog(cx) {
            focus_view.read(cx).focus_handle(cx).focus(window, cx);
        }
    });
}

struct VergeImportDialog {
    summary: ClashVergeSummary,
    first_run: bool,
    import_profiles: bool,
    import_settings: bool,
    importing: bool,
    completed: bool,
    marker_written: bool,
    error: Option<String>,
    focus_handle: FocusHandle,
    scroll: ScrollHandle,
}

impl Focusable for VergeImportDialog {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl VergeImportDialog {
    fn new(summary: ClashVergeSummary, first_run: bool, cx: &Context<Self>) -> Self {
        Self {
            summary,
            first_run,
            import_profiles: true,
            import_settings: true,
            importing: false,
            completed: false,
            marker_written: false,
            error: None,
            focus_handle: cx.focus_handle(),
            scroll: ScrollHandle::new(),
        }
    }

    fn mark_dismissed(&mut self) {
        if self.first_run && !self.completed && !self.marker_written {
            self.marker_written = true;
            tokio::spawn(async {
                let _ = feat::write_clash_verge_import_marker().await;
            });
        }
    }

    fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.importing {
            return;
        }
        self.mark_dismissed();
        window.close_dialog(cx);
    }

    fn start_import(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.importing || (!self.import_profiles && !self.import_settings) {
            return;
        }
        let options = ClashVergeImportOptions {
            import_profiles: self.import_profiles,
            import_settings: self.import_settings,
        };
        self.importing = true;
        self.error = None;
        cx.notify();

        let task = tokio::spawn(feat::import_from_clash_verge(options));
        cx.spawn_in(window, async move |this, cx| {
            let outcome = task
                .await
                .map_err(|err| err.to_string())
                .and_then(|res| res.map_err(|err| format!("{err:#}")));
            let _ = this.update_in(cx, |view, window, cx| {
                view.importing = false;
                match outcome {
                    Ok(report) => {
                        view.completed = true;
                        view.marker_written = true;
                        kit::notice(format_success_notice(&report));
                        window.close_dialog(cx);
                    }
                    Err(err) => {
                        view.error = Some(err);
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }
}

fn format_success_notice(report: &ClashVergeImportReport) -> String {
    let skipped = report.skipped_missing.len() + report.skipped_file_conflict.len();
    // Without the settings, the network switches keep whatever state they had.
    let text = match (report.imported_settings, skipped) {
        (true, 0) => t!("settings.modals.vergeImport.messages.success"),
        (true, _) => t!("settings.modals.vergeImport.messages.successWithSkipped"),
        (false, 0) => t!("settings.modals.vergeImport.messages.profilesSuccess"),
        (false, _) => t!("settings.modals.vergeImport.messages.profilesSuccessWithSkipped"),
    };
    format::template(&text, &[("{{skipped}}", &skipped.to_string())])
}

impl Render for VergeImportDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let available = window.viewport_size();
        // Title, footer and padding take 137. Centering leaves the same margin above and below.
        let margins = caption::CLEARANCE.max(35.) * 2.;
        let body_max_h = (available.height - px(137. + margins)).max(px(120.));

        let summary_text = format::template(
            &t!("settings.modals.vergeImport.foundSummary"),
            &[
                ("{{subscriptions}}", &self.summary.remote_count.to_string()),
                ("{{local}}", &self.summary.local_count.to_string()),
            ],
        );

        let profiles_label = t!("settings.modals.vergeImport.options.profiles");
        let settings_label = t!("settings.modals.vergeImport.options.settings");
        let not_now_label = t!("settings.modals.vergeImport.actions.notNow");
        let import_label = t!("settings.modals.vergeImport.actions.import");

        let options_box = kit::column()
            .gap(px(8.))
            .p(px(12.))
            .rounded(px(style::RADIUS_MD))
            .bg(theme.muted.opacity(0.45))
            .border_1()
            .border_color(theme.border)
            .child(
                Checkbox::new("verge-import-profiles")
                    .checked(self.import_profiles)
                    .disabled(self.importing)
                    .label(profiles_label)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.import_profiles = *checked;
                        this.error = None;
                        cx.notify();
                    })),
            )
            .child(
                Checkbox::new("verge-import-settings")
                    .checked(self.import_settings)
                    .disabled(self.importing)
                    .label(settings_label)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.import_settings = *checked;
                        this.error = None;
                        cx.notify();
                    })),
            );

        let body = kit::column()
            .id("verge-import-body")
            .gap(px(12.))
            .w_full()
            .max_h(body_max_h)
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(
                div()
                    .text_size(px(14.))
                    .line_height(px(20.))
                    .text_color(theme.foreground)
                    .child(t!("settings.modals.vergeImport.description")),
            )
            .child(kit::banner(Tone::Primary, None, summary_text, None, cx))
            .child(options_box)
            .when(self.import_settings, |col| {
                col.child(
                    div()
                        .text_size(px(style::TEXT_SM))
                        .line_height(px(18.))
                        .text_color(theme.muted_foreground)
                        .child(t!("settings.modals.vergeImport.note")),
                )
            })
            .when_some(self.error.as_ref(), |col, message| {
                let text = format::template(
                    &t!("settings.modals.vergeImport.messages.failed"),
                    &[("{{error}}", message)],
                );
                col.child(kit::banner(Tone::Error, None, text, None, cx))
            });

        let can_import = !self.importing && (self.import_profiles || self.import_settings);

        let footer = kit::row()
            .flex_shrink_0()
            .flex_wrap()
            .justify_end()
            .gap(px(8.))
            .pt(px(12.))
            .border_t_1()
            .border_color(theme.border)
            .child(
                Button::new("verge-import-not-now")
                    .outline()
                    .accessibility_label(not_now_label.clone())
                    .min_w(px(72.))
                    .h(px(34.))
                    .px(px(14.))
                    .rounded(px(8.))
                    .text_color(theme.foreground)
                    .border_color(theme.border)
                    .disabled(self.importing)
                    .label(not_now_label)
                    .on_click(cx.listener(|this, _, window, cx| this.dismiss(window, cx))),
            )
            .child(
                Button::new("verge-import-confirm")
                    .primary()
                    .accessibility_label(import_label.clone())
                    .min_w(px(72.))
                    .h(px(34.))
                    .px(px(14.))
                    .rounded(px(8.))
                    .disabled(!can_import)
                    .when(self.importing, kit::loading_button)
                    .label(import_label)
                    .on_click(cx.listener(|this, _, window, cx| this.start_import(window, cx))),
            );

        kit::column()
            .gap(px(12.))
            .w_full()
            .track_focus(&self.focus_handle)
            .child(kit::scroll_frame(body, &self.scroll).w_full())
            .child(footer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_imported_settings_report_the_network_switches_as_off() {
        crate::ui::locale::select(Some("en"));
        for (imported_settings, missing) in [(true, 0), (true, 1), (false, 0), (false, 1)] {
            let text = format_success_notice(&ClashVergeImportReport {
                imported_settings,
                skipped_missing: vec!["lost.yaml".to_owned(); missing],
                ..ClashVergeImportReport::default()
            });
            assert_eq!(text.contains("TUN"), imported_settings, "{text}");
            assert_eq!(text.contains("1 skipped"), missing == 1, "{text}");
        }
    }
}
