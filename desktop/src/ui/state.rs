//! Native equivalents of local view preferences. Runtime and profile settings
//! belong to Config. Only display choices belong here.
use gpui::{App, Global};
use phoenix_logging::{Type, logging};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};
use std::{borrow::Cow, marker::PhantomData, sync::Arc};
use tokio::sync::watch;

use crate::utils::{dirs, help};

type Values = Map<String, Value>;

pub(crate) struct Store {
    values: Arc<Values>,
    writer: watch::Sender<Option<Arc<Values>>>,
}

impl Global for Store {}

impl Store {
    pub(crate) async fn load() -> Self {
        let mut values = Values::new();
        let (writer, changes) = watch::channel::<Option<Arc<Values>>>(None);
        if let Ok(root) = dirs::app_home_dir() {
            let path = root.join("ui.json");
            match tokio::fs::read(&path).await {
                Ok(bytes) => match serde_json::from_slice(&bytes) {
                    Ok(saved) => values = saved,
                    Err(err) => logging!(warn, Type::Config, "Could not parse UI preferences: {err}"),
                },
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => logging!(warn, Type::Config, "Could not read UI preferences: {err}"),
            }
            tokio::spawn(phoenix_task::watch_task::run(
                changes,
                move |values, _| {
                    let path = path.clone();
                    async move {
                        let result = async {
                            let json = serde_json::to_string_pretty(values.as_ref())?;
                            help::save_yaml_str(&path, &json, None).await
                        }
                        .await;
                        if let Err(err) = result {
                            logging!(warn, Type::Config, "Could not save UI preferences: {err:#}");
                        }
                    }
                },
                |_| logging!(error, Type::Config, "UI preference writer panicked"),
            ));
        }
        Self {
            values: Arc::new(values),
            writer,
        }
    }
}

/// Each view declares its own typed keys. A stale value only resets its own key.
pub(super) struct Preference<T>(Cow<'static, str>, PhantomData<T>);

impl<T: DeserializeOwned + Serialize> Preference<T> {
    pub(super) const fn new(name: &'static str) -> Self {
        Self(Cow::Borrowed(name), PhantomData)
    }

    pub(super) fn for_profile(&self, uid: &str) -> Self {
        Self(Cow::Owned(format!("{}.{uid}", self.0)), PhantomData)
    }

    pub(super) fn get(&self, cx: &App) -> Option<T> {
        let value = cx.try_global::<Store>()?.values.get(self.0.as_ref())?;
        T::deserialize(value).ok()
    }

    pub(super) fn set(&self, value: &T, cx: &mut App) {
        let Ok(value) = serde_json::to_value(value) else { return };
        let store = cx.global_mut::<Store>();
        if store.values.get(self.0.as_ref()) == Some(&value) {
            return;
        }
        Arc::make_mut(&mut store.values).insert(self.0.to_string(), value);
        if store.writer.send(Some(Arc::clone(&store.values))).is_err() {
            logging!(warn, Type::Config, "UI preferences are unavailable");
        }
    }
}
