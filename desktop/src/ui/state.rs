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
    // The channel owns the current map. Only a save in progress needs a separate snapshot.
    values: watch::Sender<Option<Arc<Values>>>,
}

impl Global for Store {}

impl Store {
    pub(crate) async fn load() -> Self {
        let mut values = Values::new();
        let path = dirs::app_home_dir().ok().map(|root| root.join("ui.json"));
        if let Some(path) = &path {
            match tokio::fs::read(path).await {
                Ok(bytes) => match serde_json::from_slice(&bytes) {
                    Ok(saved) => values = saved,
                    Err(err) => logging!(warn, Type::Config, "Could not parse UI preferences: {err}"),
                },
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => logging!(warn, Type::Config, "Could not read UI preferences: {err}"),
            }
        }
        let (values, changes) = watch::channel(Some(Arc::new(values)));
        if let Some(path) = path {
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
        Self { values }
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
        let values = cx.try_global::<Store>()?.values.borrow();
        T::deserialize(values.as_ref()?.get(self.0.as_ref())?).ok()
    }

    pub(super) fn set(&self, value: &T, cx: &App) {
        self.set_in(value, cx.global::<Store>());
    }

    fn set_in(&self, value: &T, store: &Store) {
        let Ok(value) = serde_json::to_value(value) else { return };
        let changed = store.values.send_if_modified(|current| {
            let values = current.get_or_insert_default();
            if values.get(self.0.as_ref()) == Some(&value) {
                return false;
            }
            Arc::make_mut(values).insert(self.0.to_string(), value);
            true
        });
        if changed && store.values.is_closed() {
            logging!(warn, Type::Config, "UI preferences are unavailable");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Arc, Preference, Store, Values, watch};

    #[test]
    fn writes_coalesce_without_copying_the_map_per_change() -> anyhow::Result<()> {
        let (values, mut changes) = watch::channel(Some(Arc::new(Values::new())));
        let store = Store { values };
        let key = Preference::new("filter");
        let address = || store.values.borrow().as_ref().map(Arc::as_ptr);
        let initial = address();
        for value in ["a", "ab", "abc"] {
            key.set_in(&value.to_owned(), &store);
            assert_eq!(address(), initial);
        }
        assert!(changes.has_changed()?);
        let saving = changes
            .borrow_and_update()
            .clone()
            .ok_or_else(|| anyhow::anyhow!("missing snapshot"))?;
        assert_eq!(saving["filter"], "abc");
        key.set_in(&"abc".to_owned(), &store);
        assert!(!changes.has_changed()?);
        assert_eq!(address(), initial);

        // An in-flight write retains its own immutable snapshot across the next burst.
        key.set_in(&"abcd".to_owned(), &store);
        let next = address();
        assert_ne!(next, initial);
        key.set_in(&"abcde".to_owned(), &store);
        Preference::new("other").set_in(&true, &store);
        assert_eq!(address(), next);
        assert_eq!(saving["filter"], "abc");
        let latest = changes
            .borrow_and_update()
            .clone()
            .ok_or_else(|| anyhow::anyhow!("missing updated snapshot"))?;
        assert_eq!(latest["filter"], "abcde");
        assert_eq!(latest["other"], true);
        assert!(!changes.has_changed()?);
        Ok(())
    }
}
