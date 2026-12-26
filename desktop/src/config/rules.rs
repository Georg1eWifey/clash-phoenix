use super::{Config, IProfiles, read_profile_item_file, runtime::IRuntime};
use anyhow::{Context as _, Result, ensure};
use phoenix_task::draft::SharedDraft;
use serde::{Deserialize, Serialize};
use serde_yaml_ng::{Mapping, Value};
use std::collections::{BTreeMap, HashSet};

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct RuleMetadata {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub disabled: Vec<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub notes: BTreeMap<String, String>,
}

pub(crate) enum RuleEdit {
    Note(String),
    Enabled(bool),
}

impl RuleMetadata {
    pub fn edit(&mut self, rule: &str, edit: RuleEdit) {
        let rule = rule.trim();
        match edit {
            RuleEdit::Enabled(enabled) => {
                self.disabled.retain(|text| text.trim() != rule);
                if !enabled {
                    self.disabled.push(rule.to_owned());
                }
            }
            RuleEdit::Note(note) => {
                if note.trim().is_empty() {
                    self.notes.remove(rule);
                } else {
                    self.notes.insert(rule.to_owned(), note);
                }
            }
        }
    }

    pub fn rename(&mut self, old: &str, new: &str) {
        if old == new {
            return;
        }
        if self.disabled.iter().any(|text| text.trim() == old) {
            self.edit(old, RuleEdit::Enabled(true));
            self.edit(new, RuleEdit::Enabled(false));
        }
        if let Some(note) = self.notes.remove(old) {
            self.notes.insert(new.to_owned(), note);
        }
    }

    pub fn take(doc: &mut Mapping) -> Result<Self> {
        let mut fields = Mapping::new();
        for key in ["disabled", "notes"] {
            if let Some(value) = doc.remove(key).filter(|v| !v.is_null()) {
                fields.insert(key.into(), value);
            }
        }
        let mut metadata: Self = serde_yaml_ng::from_value(Value::Mapping(fields))?;
        if metadata.notes.keys().any(|key| key.trim() != key) {
            metadata.notes = metadata
                .notes
                .into_iter()
                .map(|(key, note)| (key.trim().to_owned(), note))
                .collect();
        }
        Ok(metadata)
    }

    pub fn write(&self, doc: &mut Mapping) -> Result<()> {
        if let Value::Mapping(fields) = serde_yaml_ng::to_value(self)? {
            doc.extend(fields);
        }
        Ok(())
    }
}

pub(crate) fn edit_companion(raw: &str, rule: &str, edit: RuleEdit) -> Result<String> {
    let mut doc = serde_yaml_ng::from_str::<Option<Mapping>>(raw)?.unwrap_or_default();
    let mut metadata = RuleMetadata::take(&mut doc)?;
    metadata.edit(rule, edit);
    metadata.write(&mut doc)?;
    Ok(serde_yaml_ng::to_string(&doc)?)
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct RuleTarget {
    pub profile_uid: String,
    pub rules_uid: String,
}

impl RuleTarget {
    pub fn current(profiles: &IProfiles) -> Option<Self> {
        let uid = profiles.current.as_ref()?;
        let rules = profiles.get_item(uid).ok()?.current_rules()?;
        let item = profiles.get_item(rules).ok()?;
        (item.itype.as_deref() == Some("rules") && item.file.is_some()).then(|| Self {
            profile_uid: uid.to_string(),
            rules_uid: rules.to_string(),
        })
    }
}

pub(crate) struct RuleSnapshot {
    pub target: RuleTarget,
    pub metadata: RuleMetadata,
    app_rules: HashSet<String>,
    runtime: SharedDraft<IRuntime>,
}

impl RuleSnapshot {
    pub fn rules(&self) -> &[Value] {
        self.runtime
            .config
            .as_ref()
            .and_then(|c| c.get("rules"))
            .and_then(Value::as_sequence)
            .map_or(&[], Vec::as_slice)
    }

    /// Whether the rule comes from the list of apps without proxy or from a blocklist, which
    /// alone can remove it.
    pub fn is_generated(&self, rule: &str) -> bool {
        self.app_rules.contains(rule) || phoenix_config_render::is_ad_block_rule(rule)
    }

    pub async fn load(count: usize, unavailable: String, mismatch: String) -> Result<Self> {
        let write = super::profiles::PROFILE_WRITE_LOCK.lock().await;
        let profiles = Config::profiles().await.data_arc();
        let target = RuleTarget::current(&profiles).with_context(|| unavailable.clone())?;
        let item = profiles.get_item(&target.rules_uid)?;
        let runtime = Config::runtime().await.data_arc();
        let raw = read_profile_item_file(item.file.as_deref())
            .await
            .context(unavailable)?;
        drop(write);
        let mut doc = serde_yaml_ng::from_str::<Option<Mapping>>(&raw)?.unwrap_or_default();
        let snapshot = Self {
            target,
            metadata: RuleMetadata::take(&mut doc)?,
            app_rules: Config::verge()
                .await
                .data_arc()
                .direct_apps
                .iter()
                .flatten()
                .filter_map(|app| phoenix_config_render::direct_app_rule(app))
                .collect(),
            runtime,
        };
        ensure!(
            snapshot.rules().len() == count && snapshot.rules().iter().all(Value::is_string),
            mismatch
        );
        Ok(snapshot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_keep_other_keys_and_remove_empty_containers() -> Result<()> {
        let initial = "prepend: ['MATCH,REJECT']\nappend: []\ndelete: [X]\nfuture: {field: 12}\n";
        let rule = "MATCH,REJECT";
        let first = edit_companion(initial, rule, RuleEdit::Note("keep".into()))?;
        let second = edit_companion(&first, rule, RuleEdit::Enabled(false))?;
        let doc: Mapping = serde_yaml_ng::from_str(&second)?;
        assert_eq!(doc["notes"][rule], "keep");
        assert_eq!(doc["disabled"][0], rule);
        let third = edit_companion(&second, rule, RuleEdit::Note(" ".into()))?;
        let last = edit_companion(&third, rule, RuleEdit::Enabled(true))?;
        assert_eq!(
            serde_yaml_ng::from_str::<Mapping>(&last)?,
            serde_yaml_ng::from_str::<Mapping>(initial)?
        );
        Ok(())
    }
}
