use anyhow::{Context as _, Result};
use phoenix_task::draft::SharedDraft;
use serde_yaml_ng::Mapping;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tristr::alias::String;

#[derive(Default, Clone)]
pub struct IRuntime {
    pub config: Option<Mapping>,
    pub(crate) dns_override: Option<super::dns::DnsOverrideState>,
    // Keys seen in the profile pipeline, including merge and script output.
    pub exists_keys: HashSet<String>,
    // TODO 或许可以用 FixMap 来存储以提升效率
    pub chain_logs: HashMap<String, Vec<(String, String)>>,
}

/// A runtime configuration and its serialized form, shared by everything that applies it.
///
/// Reading the file back instead could pick up a later edit that was never validated.
pub(crate) struct RuntimeSnapshot {
    pub(super) runtime: SharedDraft<IRuntime>,
    pub yaml: Arc<std::string::String>,
}

impl RuntimeSnapshot {
    pub fn config(&self) -> Result<&Mapping> {
        self.runtime.config.as_ref().context(MISSING_RUNTIME)
    }
}

pub(super) const MISSING_RUNTIME: &str = "failed to generate runtime config, might need to restart application";
