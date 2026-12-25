//! The one path a configuration change takes, and the way back when a step of it fails.
//!
//! Drafts are staged, rendered to a runtime, validated, written, handed to the core and persisted,
//! in that order. Callers run the steps their change needs and own the locks: configuration write,
//! then configuration update, before a transaction begins, and the core lifecycle inside a step.

use super::{
    Config, IProfiles,
    runtime::{IRuntime, RuntimeSnapshot},
    snapshot::{FileSnapshot, restore_files},
};
use crate::core::{
    CoreManager,
    notify::{Refresh, announce},
    proxy_control::rollback_failure,
    validate::{CoreConfigValidator, ValidationOutcome},
};
use anyhow::Result;
use phoenix_task::draft::{Draft, DraftBusy, DraftLayer, DraftTransaction, SharedDraft};
use std::{path::PathBuf, sync::Arc};

/// Everything a transaction needs from outside its drafts.
pub(crate) trait TransactionEnv: Send + Sync {
    /// Renders the staged settings with `profiles`, or with the current profiles.
    fn render(&self, profiles: Option<&IProfiles>) -> impl Future<Output = Result<IRuntime>> + Send;
    fn validate(&self, yaml: &str) -> impl Future<Output = Result<ValidationOutcome>> + Send;
    fn write(&self, yaml: &str) -> impl Future<Output = Result<PathBuf>> + Send;
    /// Identifies the core that serves right now. A core that starts again gets a new number.
    fn serving_core(&self) -> Option<u64>;
    /// The core kept a runtime whose change was otherwise undone.
    fn announce_kept_runtime(&self);
}

pub(crate) struct RealEnv;

impl TransactionEnv for RealEnv {
    async fn render(&self, profiles: Option<&IProfiles>) -> Result<IRuntime> {
        match profiles {
            Some(profiles) => Config::render(profiles).await,
            None => Config::render(&Config::profiles().await.latest_arc()).await,
        }
    }

    async fn validate(&self, yaml: &str) -> Result<ValidationOutcome> {
        CoreConfigValidator::global().validate_config_outcome_with(yaml).await
    }

    async fn write(&self, yaml: &str) -> Result<PathBuf> {
        Config::write_runtime_file(yaml).await
    }

    fn serving_core(&self) -> Option<u64> {
        CoreManager::global().current_core_readiness_generation()
    }

    fn announce_kept_runtime(&self) {
        announce(Refresh::Clash);
    }
}

#[must_use = "a transaction that is dropped without committing discards its drafts"]
pub(crate) struct ConfigTransaction<'a, E: TransactionEnv = RealEnv> {
    env: E,
    drafts: DraftTransaction<'a>,
    runtime: &'a Draft<IRuntime>,
    original_runtime: SharedDraft<IRuntime>,
    files: Vec<FileSnapshot>,
}

impl<'a> ConfigTransaction<'a> {
    /// Claims the source layers to be staged, and the runtime they render to.
    pub(crate) fn begin(runtime: &'a Draft<IRuntime>, sources: Vec<&'a dyn DraftLayer>) -> Result<Self, DraftBusy> {
        Self::begin_in(RealEnv, runtime, sources)
    }
}

impl<'a, E: TransactionEnv> ConfigTransaction<'a, E> {
    pub(crate) fn begin_in(
        env: E,
        runtime: &'a Draft<IRuntime>,
        mut sources: Vec<&'a dyn DraftLayer>,
    ) -> Result<Self, DraftBusy> {
        sources.push(runtime);
        let drafts = DraftTransaction::begin(sources)?;
        Ok(Self {
            env,
            drafts,
            runtime,
            original_runtime: runtime.data_arc(),
            files: Vec::new(),
        })
    }

    /// Puts these files back if the change fails after this point.
    pub(crate) fn restore_on_failure(&mut self, files: Vec<FileSnapshot>) {
        self.files = files;
    }

    pub(crate) async fn render(&self, profiles: Option<&IProfiles>) -> Result<()> {
        self.runtime.replace_draft(self.env.render(profiles).await?);
        Ok(())
    }

    /// Returns the rendered runtime in the exact form that was checked, or why it was rejected.
    pub(crate) async fn check(&self) -> Result<std::result::Result<RuntimeSnapshot, ValidationOutcome>> {
        let snapshot = Config::snapshot_of(self.runtime.clone()).await?;
        let outcome = self.env.validate(&snapshot.yaml).await?;
        Ok(if outcome.is_valid() { Ok(snapshot) } else { Err(outcome) })
    }

    pub(crate) async fn write(&self, checked: &RuntimeSnapshot) -> Result<PathBuf> {
        self.env.write(&checked.yaml).await
    }

    /// Runs a step that makes the core load the rendered runtime.
    pub(crate) async fn activate(&self, change: impl Future<Output = Result<()>>) -> Result<()> {
        let previous = self.env.serving_core();
        let result = change.await;
        self.retain_applied_runtime(previous, &result);
        result
    }

    /// A core that serves the new runtime keeps it, even if a later step such as the system proxy failed.
    fn retain_applied_runtime(&self, previous: Option<u64>, result: &Result<()>) {
        if result.is_ok() || self.env.serving_core().is_some_and(|current| Some(current) != previous) {
            self.runtime.apply();
        }
    }

    /// Checks and writes the rendered runtime, then activates it.
    /// A rejected runtime reaches neither the file nor the core.
    pub(crate) async fn apply(
        &self,
        activate: impl AsyncFnOnce(PathBuf, RuntimeSnapshot) -> Result<()>,
    ) -> Result<ValidationOutcome> {
        let snapshot = match self.check().await? {
            Ok(snapshot) => snapshot,
            Err(rejected) => return Ok(rejected),
        };
        let path = self.write(&snapshot).await?;
        self.activate(activate(path, snapshot)).await?;
        Ok(ValidationOutcome::Valid)
    }

    /// Whether the core already loaded a runtime of this transaction.
    pub(crate) fn runtime_was_applied(&self) -> bool {
        !Arc::ptr_eq(&self.original_runtime, &self.runtime.data_arc())
    }

    pub(crate) fn commit(self) {
        self.drafts.commit();
    }

    /// Undoes the change: the drafts first, because recovery reads the committed layers, then the
    /// files, then whatever `recover` has to do about the core.
    pub(crate) async fn roll_back(mut self, recover: impl AsyncFnOnce() -> Result<()>) -> Result<()> {
        if self.runtime_was_applied() {
            // Restoring this file would only hide what the core runs.
            self.files.retain(|file| !file.is_runtime());
            self.env.announce_kept_runtime();
        }
        self.drafts.rollback();
        let restored = restore_files(&self.files).await;
        if restored.is_err()
            && let Ok(committed) = Config::snapshot_of(self.runtime.clone()).await
        {
            // The runtime file can be rendered again even if its copy could not be put back.
            let _ = self.env.write(&committed.yaml).await;
        }
        // A file that cannot be restored must not also cost the user the running core.
        match (restored, recover().await) {
            (Ok(()), recovered) => recovered,
            (Err(file_error), Ok(())) => Err(file_error),
            (Err(file_error), Err(core_error)) => {
                Err(core_error.context(format!("failed to restore configuration files: {file_error:#}")))
            }
        }
    }

    /// Rolls back after `error` and returns it, joined with a failure of the rollback itself.
    pub(crate) async fn fail(self, error: anyhow::Error, recover: impl AsyncFnOnce() -> Result<()>) -> anyhow::Error {
        match self.roll_back(recover).await {
            Ok(()) => error,
            Err(rollback_error) => rollback_failure(error, rollback_error),
        }
    }
}

#[cfg(test)]
pub(crate) use fake::FakeEnv;

#[cfg(test)]
mod fake {
    use super::{IProfiles, IRuntime, PathBuf, Result, TransactionEnv, ValidationOutcome};
    use parking_lot::Mutex;
    use std::sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    };

    /// A machine that renders a marked runtime and fails at one named step.
    #[derive(Clone, Default)]
    pub(crate) struct FakeEnv {
        fail_at: Option<&'static str>,
        steps: Arc<Mutex<Vec<&'static str>>>,
        core: Arc<AtomicU64>,
        kept_runtime: Arc<AtomicBool>,
        run_file: Option<PathBuf>,
    }

    impl FakeEnv {
        pub(crate) fn failing_at(fail_at: Option<&'static str>) -> Self {
            let env = Self {
                fail_at,
                ..Self::default()
            };
            env.restart_core();
            env
        }

        pub(crate) fn writing_to(mut self, run_file: PathBuf) -> Self {
            self.run_file = Some(run_file);
            self
        }

        pub(crate) fn step(&self, step: &'static str) -> Result<()> {
            self.steps.lock().push(step);
            anyhow::ensure!(self.fail_at != Some(step), "{step} failed");
            Ok(())
        }

        /// A new core serves from now on.
        pub(crate) fn restart_core(&self) {
            self.core.fetch_add(1, Ordering::AcqRel);
        }

        pub(crate) fn steps(&self) -> Vec<&'static str> {
            self.steps.lock().clone()
        }

        pub(crate) fn kept_runtime(&self) -> bool {
            self.kept_runtime.load(Ordering::Acquire)
        }

        pub(crate) fn runtime(mode: &str) -> IRuntime {
            IRuntime {
                config: Some(std::iter::once(("mode".into(), mode.into())).collect()),
                ..IRuntime::default()
            }
        }
    }

    impl TransactionEnv for FakeEnv {
        async fn render(&self, _: Option<&IProfiles>) -> Result<IRuntime> {
            self.step("render")?;
            Ok(Self::runtime("new"))
        }

        async fn validate(&self, yaml: &str) -> Result<ValidationOutcome> {
            self.step("validate")?;
            assert!(yaml.contains("new"), "only the candidate is checked: {yaml}");
            Ok(if self.fail_at == Some("reject") {
                ValidationOutcome::invalid_from_message("the core rejected it")
            } else {
                ValidationOutcome::Valid
            })
        }

        async fn write(&self, yaml: &str) -> Result<PathBuf> {
            let path = self.run_file.clone().unwrap_or_default();
            if self.run_file.is_some() {
                // A failed write can still have touched the file.
                tokio::fs::write(&path, yaml).await?;
            }
            self.step("write")?;
            Ok(path)
        }

        fn serving_core(&self) -> Option<u64> {
            Some(self.core.load(Ordering::Acquire))
        }

        fn announce_kept_runtime(&self) {
            self.kept_runtime.store(true, Ordering::Release);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::{IVerge, snapshot::capture_files},
        constants::files::RUNTIME_CONFIG,
    };

    struct Fixture {
        root: PathBuf,
        verge: Draft<IVerge>,
        runtime: Draft<IRuntime>,
    }

    impl Fixture {
        async fn new() -> Result<Self> {
            let root = std::env::temp_dir().join(format!("config-transaction-{}", nanoid::nanoid!()));
            tokio::fs::create_dir_all(&root).await?;
            for file in ["verge.yaml", RUNTIME_CONFIG] {
                tokio::fs::write(root.join(file), "old").await?;
            }
            Ok(Self {
                root,
                verge: Draft::new(IVerge {
                    language: Some("old".into()),
                    ..IVerge::default()
                }),
                runtime: Draft::new(FakeEnv::runtime("old")),
            })
        }

        /// A change that uses every step, as saving the proxy ports does.
        async fn change(&self, env: &FakeEnv) -> Result<()> {
            let files = [self.root.join("verge.yaml"), self.root.join(RUNTIME_CONFIG)];
            let env = env.clone().writing_to(files[1].clone());
            let mut transaction = ConfigTransaction::begin_in(env.clone(), &self.runtime, vec![&self.verge])?;
            self.verge.edit_draft(|draft| draft.language = Some("new".into()));
            transaction.restore_on_failure(capture_files(&files).await?);
            let result = async {
                transaction.render(None).await?;
                let outcome = transaction
                    .apply(async |_, _| {
                        env.step("activate")?;
                        env.restart_core();
                        env.step("proxy")
                    })
                    .await?;
                anyhow::ensure!(outcome.is_valid(), "{outcome}");
                tokio::fs::write(&files[0], "new").await?;
                env.step("persist")
            }
            .await;
            match result {
                Ok(()) => {
                    transaction.commit();
                    Ok(())
                }
                Err(error) => Err(transaction.fail(error, async || env.step("recover")).await),
            }
        }

        async fn file(&self, name: &str) -> Result<String> {
            Ok(tokio::fs::read_to_string(self.root.join(name)).await?.trim().to_owned())
        }

        fn mode(&self) -> Option<String> {
            // Neither layer may keep a draft that a later change would commit.
            assert!(Arc::ptr_eq(&self.runtime.data_arc(), &self.runtime.latest_arc()));
            assert!(Arc::ptr_eq(&self.verge.data_arc(), &self.verge.latest_arc()));
            let runtime = self.runtime.data_arc();
            Some(runtime.config.as_ref()?.get("mode")?.as_str()?.to_owned())
        }

        fn language(&self) -> Option<String> {
            self.verge.data_arc().language.as_ref().map(ToString::to_string)
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    #[tokio::test]
    async fn a_change_that_lands_commits_every_layer() -> Result<()> {
        let (fixture, env) = (Fixture::new().await?, FakeEnv::failing_at(None));

        fixture.change(&env).await?;

        assert_eq!(
            env.steps(),
            ["render", "validate", "write", "activate", "proxy", "persist"]
        );
        assert_eq!(fixture.mode().as_deref(), Some("new"));
        assert_eq!(fixture.language().as_deref(), Some("new"));
        assert_eq!(fixture.file("verge.yaml").await?, "new");
        assert_eq!(fixture.file(RUNTIME_CONFIG).await?, "mode: new");
        assert!(!env.kept_runtime());
        Ok(())
    }

    #[tokio::test]
    async fn a_step_that_fails_before_the_core_serves_restores_everything() -> Result<()> {
        for (fail_at, reached) in [
            ("render", &["render"][..]),
            ("validate", &["render", "validate"]),
            ("reject", &["render", "validate"]),
            ("write", &["render", "validate", "write"]),
            ("activate", &["render", "validate", "write", "activate"]),
        ] {
            let (fixture, env) = (Fixture::new().await?, FakeEnv::failing_at(Some(fail_at)));

            let error = fixture.change(&env).await.err().map(|error| format!("{error:#}"));

            let expected = if fail_at == "reject" {
                "the core rejected it".to_owned()
            } else {
                format!("{fail_at} failed")
            };
            assert_eq!(error, Some(expected));
            assert_eq!(env.steps(), [reached, &["recover"]].concat(), "{fail_at}");
            assert_eq!(fixture.mode().as_deref(), Some("old"), "{fail_at}");
            assert_eq!(fixture.language().as_deref(), Some("old"), "{fail_at}");
            assert_eq!(fixture.file(RUNTIME_CONFIG).await?, "old", "{fail_at}");
            assert_eq!(fixture.file("verge.yaml").await?, "old", "{fail_at}");
            assert!(!env.kept_runtime(), "{fail_at}");
        }
        Ok(())
    }

    #[tokio::test]
    async fn a_failure_after_the_core_serves_keeps_the_runtime_it_loaded() -> Result<()> {
        for fail_at in ["proxy", "persist"] {
            let (fixture, env) = (Fixture::new().await?, FakeEnv::failing_at(Some(fail_at)));

            let error = fixture.change(&env).await.err().map(|error| format!("{error:#}"));

            assert_eq!(error, Some(format!("{fail_at} failed")));
            // The core cannot be made to forget the runtime, so memory and file keep telling the truth.
            assert_eq!(fixture.mode().as_deref(), Some("new"), "{fail_at}");
            assert_eq!(fixture.file(RUNTIME_CONFIG).await?, "mode: new", "{fail_at}");
            // The setting itself was not saved.
            assert_eq!(fixture.language().as_deref(), Some("old"), "{fail_at}");
            assert_eq!(fixture.file("verge.yaml").await?, "old", "{fail_at}");
            assert!(env.kept_runtime(), "{fail_at}");
        }
        Ok(())
    }

    #[tokio::test]
    async fn a_dropped_transaction_discards_its_drafts_and_frees_the_layers() -> Result<()> {
        let (fixture, env) = (Fixture::new().await?, FakeEnv::failing_at(None));
        let transaction = ConfigTransaction::begin_in(env.clone(), &fixture.runtime, vec![&fixture.verge])?;
        transaction.render(None).await?;
        assert!(ConfigTransaction::begin_in(env.clone(), &fixture.runtime, Vec::new()).is_err());

        drop(transaction);

        assert_eq!(fixture.mode().as_deref(), Some("old"));
        assert!(ConfigTransaction::begin_in(env, &fixture.runtime, vec![&fixture.verge]).is_ok());
        Ok(())
    }

    #[tokio::test]
    async fn the_core_is_recovered_even_when_a_file_cannot_be_restored() -> Result<()> {
        let (fixture, env) = (Fixture::new().await?, FakeEnv::failing_at(Some("recover")));
        let run_file = fixture.root.join(RUNTIME_CONFIG);
        let mut transaction =
            ConfigTransaction::begin_in(env.clone().writing_to(run_file.clone()), &fixture.runtime, Vec::new())?;
        let blocked = fixture.root.join("gone/verge.yaml");
        tokio::fs::create_dir_all(fixture.root.join("gone")).await?;
        tokio::fs::write(&blocked, "old").await?;
        transaction.restore_on_failure(capture_files(&[blocked]).await?);
        tokio::fs::remove_dir_all(fixture.root.join("gone")).await?;

        let error = transaction
            .fail(anyhow::anyhow!("persist failed"), async || env.step("recover"))
            .await;

        let text = format!("{error:#}");
        for part in [
            "persist failed",
            "recover failed",
            "failed to restore configuration files",
        ] {
            assert!(text.contains(part), "{part:?} is missing from {text}");
        }
        assert_eq!(env.steps(), ["write", "recover"]);
        assert_eq!(
            fixture.file(RUNTIME_CONFIG).await?,
            "mode: old",
            "rendered from the committed runtime"
        );
        Ok(())
    }
}
