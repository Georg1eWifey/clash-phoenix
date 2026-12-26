use gpui::{Context, Div, IntoElement as _, ParentElement as _, SharedString, Styled as _, Window};
use gpui_component::{Disableable as _, button::ButtonVariants as _};
use serde_yaml_ng::{Mapping, Value};

use super::form::{Editable, SectionForm, TextInput};
use super::model::{ControllerDraft, CorsDraft};
use super::validation::normalize_controller_address;
use super::widgets::{card_title, copy_button, delete_button, field_block, mono_badge, setting};
use super::{NetworkSettings, Snapshot};
use crate::config::IVerge;
use crate::ui::{kit, locale::t};

pub(super) struct State {
    pub(super) form: SectionForm<ControllerDraft>,
    address: TextInput,
    secret: TextInput,
    pub(super) cors: SectionForm<CorsDraft>,
    /// The origin being typed.
    pub(super) entry: SectionForm<String>,
    origin: TextInput,
}

impl State {
    pub(super) fn new(window: &mut Window, cx: &mut Context<NetworkSettings>) -> Self {
        let mut form = SectionForm::new("controller", ControllerDraft::default(), |view| {
            &mut view.controller.form
        });
        let mut entry = SectionForm::new("cors-origin", String::new(), |view| &mut view.controller.entry);
        let placeholder = crate::constants::network::DEFAULT_EXTERNAL_CONTROLLER;
        Self {
            address: form.line(placeholder, |controller| &mut controller.address, window, cx),
            secret: form.secret(|controller| &mut controller.secret, window, cx),
            form,
            cors: SectionForm::new("cors", CorsDraft::default(), |view| &mut view.controller.cors),
            origin: entry.line("https://yacd.metacubex.one", |origin| origin, window, cx),
            entry,
        }
    }
}

impl Editable for ControllerDraft {
    fn load(snap: &Snapshot) -> Self {
        Self::from_configs(&snap.verge, &snap.clash.0, &snap.info)
    }

    fn invalid(&self, _: &Self) -> Option<SharedString> {
        if !self.enabled {
            None
        } else if self.address.is_empty() {
            Some(t!("settings.sections.externalController.messages.addressRequired"))
        } else if normalize_controller_address(&self.address).is_none() {
            Some("Enter an address such as 127.0.0.1:9097".into())
        } else {
            self.secret
                .is_empty()
                .then(|| t!("settings.sections.externalController.messages.secretRequired"))
        }
    }

    fn save(view: &mut NetworkSettings, cx: &mut Context<NetworkSettings>) {
        let form = &view.controller.form;
        let (draft, saved) = (form.value(), form.saved());
        let verge = (draft.enabled != saved.enabled).then(|| IVerge {
            enable_external_controller: Some(draft.enabled),
            ..IVerge::default()
        });
        let mut patch = Mapping::new();
        // The switch alone turns the listener off, so the address is kept for the next time and
        // edits made before switching off are not saved.
        let mut stored = Self {
            enabled: draft.enabled,
            ..saved.clone()
        };
        if draft.enabled {
            stored.address = normalize_controller_address(&draft.address).unwrap_or_default();
            stored.secret.clone_from(&draft.secret);
            let current = view.snap.clash.0.get("external-controller").and_then(Value::as_str);
            if current != Some(stored.address.as_str()) {
                patch.insert("external-controller".into(), stored.address.clone().into());
            }
            if draft.secret != saved.secret {
                patch.insert("secret".into(), stored.secret.clone().into());
            }
        }
        form.write(
            async move {
                if let Some(verge) = verge {
                    crate::feat::patch_verge_config(verge).await?;
                }
                if !patch.is_empty() {
                    crate::feat::patch_clash(&patch).await?;
                }
                Ok(())
            },
            |view, result, _| match result {
                Ok(()) => {
                    view.controller.form.show(stored);
                    kit::notice(t!("shared.feedback.notifications.common.saveSuccess"));
                }
                Err(err) => kit::error(format!(
                    "{}: {err}",
                    t!("shared.feedback.notifications.common.saveFailed")
                )),
            },
            cx,
        );
    }
}

impl Editable for CorsDraft {
    fn load(snap: &Snapshot) -> Self {
        Self::from_mapping(snap.effective("external-controller-cors"))
    }

    fn save(view: &mut NetworkSettings, cx: &mut Context<NetworkSettings>) {
        let form = &view.controller.cors;
        let mut patch = Mapping::new();
        patch.insert("external-controller-cors".into(), form.value().to_mapping().into());
        form.write_as(
            form.value().clone(),
            async move {
                crate::feat::patch_clash(&patch).await?;
                crate::feat::restart_core().await?;
                Ok(())
            },
            cx,
        );
    }
}

impl NetworkSettings {
    pub(super) fn render_controller(&self, cx: &Context<Self>) -> Div {
        let state = &self.controller;
        let draft = state.form.value();
        let disabled = state.form.busy() || !draft.enabled;
        let enable = state.form.switch(
            "controller-enable",
            draft.enabled,
            false,
            |controller, on| controller.enabled = on,
            cx,
        );
        kit::card(cx)
            .child(card_title(
                t!("settings.sections.externalController.title"),
                Some("Lets dashboards and other tools manage the core over HTTP. Saving restarts the core.".into()),
                None,
                cx,
            ))
            .child(setting(
                t!("settings.sections.externalController.fields.enable"),
                None,
                enable,
                cx,
            ))
            .child(setting(
                t!("settings.sections.externalController.fields.address"),
                None,
                kit::row().child(state.address.sized(220., disabled)).child(copy_button(
                    "controller-copy-address",
                    draft.address.clone(),
                    t!("settings.sections.externalController.messages.controllerCopied"),
                )),
                cx,
            ))
            .child(setting(
                t!("settings.sections.externalController.fields.secret"),
                None,
                kit::row().child(state.secret.sized(220., disabled)).child(copy_button(
                    "controller-copy-secret",
                    draft.secret.clone(),
                    t!("settings.sections.externalController.messages.secretCopied"),
                )),
                cx,
            ))
    }

    pub(super) fn cors_card(&self, cx: &Context<Self>) -> Div {
        let form = &self.controller.cors;
        let saving = form.busy();
        let origins = form.value().allow_origins.iter().enumerate().map(|(index, origin)| {
            kit::row()
                .justify_between()
                .child(mono_badge(origin.clone(), cx))
                .child(
                    delete_button(("cors-remove", index))
                        .disabled(saving)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.controller.cors.edit(|cors| {
                                cors.allow_origins.remove(index);
                            });
                            cx.notify();
                        })),
                )
        });
        let add = kit::button("cors-add", t!("settings.sections.externalCors.actions.add"))
            .ghost()
            .disabled(saving)
            .on_click(cx.listener(|this, _, _, cx| this.add_cors_origin(cx)));
        kit::card(cx)
            .child(card_title(
                t!("settings.sections.externalCors.title"),
                Some("Browser origins allowed to call the controller. Saving restarts the core.".into()),
                None,
                cx,
            ))
            .child(setting(
                t!("settings.sections.externalCors.fields.allowPrivateNetwork"),
                None,
                form.switch(
                    "cors-private",
                    form.value().allow_private_network,
                    false,
                    |cors, on| cors.allow_private_network = on,
                    cx,
                ),
                cx,
            ))
            .child(field_block(
                t!("settings.sections.externalCors.fields.allowedOrigins"),
                None,
                kit::column()
                    .gap_1()
                    .children(origins)
                    .child(kit::row().child(self.controller.origin.fill(saving)).child(add))
                    .into_any_element(),
                cx,
            ))
    }

    pub(super) fn add_cors_origin(&mut self, cx: &mut Context<Self>) {
        let state = &mut self.controller;
        let origin = state.entry.value().clone();
        // The core also accepts `*` for any origin.
        if origin != "*" && !url::Url::parse(&origin).is_ok_and(|url| url.has_host()) {
            return kit::error(t!("settings.sections.externalCors.placeholders.origin"));
        }
        if !state.cors.value().allow_origins.contains(&origin) {
            state.cors.edit(|cors| cors.allow_origins.push(origin));
        }
        state.entry.show(String::new());
        cx.notify();
    }
}
