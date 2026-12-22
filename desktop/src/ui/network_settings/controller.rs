use gpui::{App, ClipboardItem, Context, Div, ParentElement as _, Styled as _, Window, div, px};
use gpui_component::{Disableable as _, Sizable as _, input::Input};
use serde_yaml_ng::{Mapping, Value};

use crate::config::IVerge;
use crate::ui::kit::{self, tr};

use super::fields::{self, Draft, Field, Queue};
use super::model::{ControllerDraft, CorsDraft};
use super::validation::normalize_controller_address;
use super::widgets::{card_title, field_block, ghost_button, mono_badge, setting_row};
use super::{NetworkSettings, SaveState, Snapshot};

pub(super) struct State {
    enabled: Draft<bool>,
    address: Field,
    secret: Field,
    saving: bool,
    allow_private: Draft<bool>,
    origins: Draft<Vec<String>>,
    new_origin: Field,
    saving_cors: bool,
}

impl State {
    pub(super) fn new(queue: &Queue, window: &mut Window, cx: &mut Context<NetworkSettings>) -> Self {
        Self {
            enabled: Draft::default(),
            address: fields::input(
                queue,
                crate::constants::network::DEFAULT_EXTERNAL_CONTROLLER,
                window,
                cx,
            ),
            secret: fields::secret(queue, window, cx),
            saving: false,
            allow_private: Draft::default(),
            origins: Draft::default(),
            new_origin: fields::input(queue, "https://yacd.metacubex.one", window, cx),
            saving_cors: false,
        }
    }

    pub(super) fn apply(&mut self, snap: &Snapshot, cx: &App) {
        let draft = ControllerDraft::from_configs(&snap.verge, &snap.clash.0, &snap.info);
        self.enabled.sync(draft.enabled);
        self.address.sync(draft.address, cx);
        self.secret.sync(draft.secret, cx);
        let cors = CorsDraft::from_mapping(snap.effective("external-controller-cors"));
        self.allow_private.sync(cors.allow_private_network);
        self.origins.sync(cors.allow_origins);
    }

    fn dirty(&self, cx: &App) -> bool {
        self.enabled.dirty() || self.address.dirty(cx) || self.secret.dirty(cx)
    }

    fn discard(&mut self, cx: &App) {
        self.enabled.reset();
        self.address.reset(cx);
        self.secret.reset(cx);
    }

    fn invalid(&self, cx: &App) -> Option<String> {
        if !self.enabled.value {
            return None;
        }
        let address = self.address.trimmed(cx);
        if address.is_empty() {
            return Some(tr(
                "settings.sections.externalController.messages.addressRequired",
                "Controller address cannot be empty",
            ));
        }
        if normalize_controller_address(&address).is_none() {
            return Some("Enter an address such as 127.0.0.1:9097".to_owned());
        }
        self.secret.trimmed(cx).is_empty().then(|| {
            tr(
                "settings.sections.externalController.messages.secretRequired",
                "Secret cannot be empty",
            )
        })
    }

    pub(super) fn save_state(&self, cx: &App) -> SaveState {
        SaveState {
            id: "controller-save",
            dirty: self.dirty(cx),
            busy: self.saving,
            error: self.invalid(cx),
            discard: |this, cx| this.controller.discard(cx),
            save: NetworkSettings::save_controller,
        }
    }

    pub(super) fn cors_save_state(&self) -> SaveState {
        SaveState {
            id: "cors-save",
            dirty: self.allow_private.dirty() || self.origins.dirty(),
            busy: self.saving_cors,
            error: None,
            discard: |this, _| {
                this.controller.allow_private.reset();
                this.controller.origins.reset();
            },
            save: NetworkSettings::save_cors,
        }
    }
}

fn copy(label: &'static str, text: String, notice: String) -> gpui_component::button::Button {
    ghost_button(label, tr("shared.actions.copy", "Copy"))
        .disabled(text.is_empty())
        .on_click(move |_, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
            kit::notice(notice.clone());
        })
}

impl NetworkSettings {
    pub(super) fn render_controller(&self, cx: &Context<Self>) -> Div {
        let state = &self.controller;
        let saving = state.saving;
        let enabled = state.enabled.value;
        kit::card(cx)
            .child(card_title(
                tr("settings.sections.externalController.title", "External Controller"),
                Some("Lets dashboards and other tools manage the core over HTTP. Saving restarts the core.".into()),
                None,
                cx,
            ))
            .child(Self::flag_row(
                "controller-enable",
                tr(
                    "settings.sections.externalController.fields.enable",
                    "Enable External Controller",
                ),
                None,
                enabled,
                saving,
                |this| &mut this.controller.enabled,
                cx,
            ))
            .child(setting_row(
                tr(
                    "settings.sections.externalController.fields.address",
                    "External Controller",
                ),
                None,
                kit::row()
                    .child(
                        div()
                            .w(px(220.))
                            .child(Input::new(&state.address.input).small().disabled(saving || !enabled)),
                    )
                    .child(copy(
                        "controller-copy-address",
                        state.address.trimmed(cx),
                        tr(
                            "settings.sections.externalController.messages.controllerCopied",
                            "Controller address copied to clipboard",
                        ),
                    )),
                cx,
            ))
            .child(setting_row(
                tr("settings.sections.externalController.fields.secret", "Core Secret"),
                None,
                kit::row()
                    .child(
                        div().w(px(220.)).child(
                            Input::new(&state.secret.input)
                                .small()
                                .mask_toggle()
                                .disabled(saving || !enabled),
                        ),
                    )
                    .child(copy(
                        "controller-copy-secret",
                        state.secret.trimmed(cx),
                        tr(
                            "settings.sections.externalController.messages.secretCopied",
                            "Secret copied to clipboard",
                        ),
                    )),
                cx,
            ))
    }

    pub(super) fn cors_card(&self, cx: &Context<Self>) -> Div {
        let state = &self.controller;
        let saving = state.saving_cors;
        let origins = state.origins.value.iter().enumerate().map(|(index, origin)| {
            kit::row()
                .justify_between()
                .child(mono_badge(origin.clone(), cx))
                .child(
                    ghost_button(("cors-remove", index), tr("shared.actions.delete", "Delete"))
                        .disabled(saving)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.controller.origins.value.remove(index);
                            cx.notify();
                        })),
                )
        });
        let origins: Vec<_> = origins.collect();
        kit::card(cx)
            .child(card_title(
                tr("settings.sections.externalCors.title", "External Cors Configuration"),
                Some("Browser origins allowed to call the controller. Saving restarts the core.".into()),
                None,
                cx,
            ))
            .child(Self::flag_row(
                "cors-private",
                tr(
                    "settings.sections.externalCors.fields.allowPrivateNetwork",
                    "Allow private network access",
                ),
                None,
                state.allow_private.value,
                saving,
                |this| &mut this.controller.allow_private,
                cx,
            ))
            .child(field_block(
                tr(
                    "settings.sections.externalCors.fields.allowedOrigins",
                    "Allowed Origins",
                ),
                None,
                kit::column().gap_1().children(origins).child(
                    kit::row()
                        .child(
                            div()
                                .flex_1()
                                .child(Input::new(&state.new_origin.input).small().disabled(saving)),
                        )
                        .child(
                            ghost_button("cors-add", tr("settings.sections.externalCors.actions.add", "Add"))
                                .disabled(saving)
                                .on_click(cx.listener(|this, _, _, cx| this.add_cors_origin(cx))),
                        ),
                ),
                cx,
            ))
    }

    pub(super) fn add_cors_origin(&mut self, cx: &mut Context<Self>) {
        let origin = self.controller.new_origin.trimmed(cx);
        // The core also accepts `*` for any origin.
        let valid = origin == "*" || url::Url::parse(&origin).is_ok_and(|url| url.has_host());
        if !valid {
            kit::error(tr(
                "settings.sections.externalCors.placeholders.origin",
                "Please enter a valid url",
            ));
            return;
        }
        if !self.controller.origins.value.contains(&origin) {
            self.controller.origins.value.push(origin);
        }
        self.controller.new_origin.set("", cx);
        cx.notify();
    }

    fn save_controller(&mut self, cx: &mut Context<Self>) {
        let state = &self.controller;
        if let Some(error) = state.invalid(cx) {
            kit::error(error);
            return;
        }
        let enable = state.enabled.value;
        let verge = state.enabled.dirty().then(|| IVerge {
            enable_external_controller: Some(enable),
            ..IVerge::default()
        });
        let address = normalize_controller_address(&state.address.trimmed(cx)).unwrap_or_default();
        let secret = state.secret.trimmed(cx);
        let mut patch = Mapping::new();
        // The switch alone turns the listener off, so the address is kept for the next time.
        if enable {
            if self.snap.clash.0.get("external-controller").and_then(Value::as_str) != Some(address.as_str()) {
                patch.insert("external-controller".into(), address.clone().into());
            }
            if state.secret.dirty(cx) {
                patch.insert("secret".into(), secret.clone().into());
            }
        }
        self.controller.saving = true;
        kit::run(
            cx,
            async move {
                if let Some(verge) = verge {
                    crate::cmd::patch_verge_config(verge).await?;
                }
                if !patch.is_empty() {
                    crate::cmd::patch_clash_config(patch).await?;
                }
                Ok(())
            },
            move |this, result, cx| {
                this.controller.saving = false;
                match result {
                    Ok(()) => {
                        if enable {
                            this.controller.address.set(address, cx);
                            this.controller.secret.set(secret, cx);
                        } else {
                            // Edits made before switching off are not saved.
                            this.controller.address.reset(cx);
                            this.controller.secret.reset(cx);
                        }
                        kit::notice(tr(
                            "shared.feedback.notifications.common.saveSuccess",
                            "Saved Successfully",
                        ));
                    }
                    Err(err) => kit::error(format!(
                        "{}: {err}",
                        tr("shared.feedback.notifications.common.saveFailed", "Failed to save")
                    )),
                }
                this.refresh(cx);
            },
        );
        cx.notify();
    }

    fn save_cors(&mut self, cx: &mut Context<Self>) {
        let cors = CorsDraft {
            allow_private_network: self.controller.allow_private.value,
            allow_origins: self.controller.origins.value.clone(),
        };
        let mut patch = Mapping::new();
        patch.insert("external-controller-cors".into(), cors.to_mapping().into());
        self.controller.saving_cors = true;
        kit::run(
            cx,
            async move {
                crate::cmd::patch_clash_config(patch).await?;
                crate::cmd::restart_core().await?;
                Ok(())
            },
            |this, result, cx| {
                this.controller.saving_cors = false;
                match result {
                    Ok(()) => kit::notice(tr(
                        "shared.feedback.notifications.common.saveSuccess",
                        "Saved Successfully",
                    )),
                    Err(err) => kit::error(err),
                }
                this.refresh(cx);
            },
        );
        cx.notify();
    }
}
