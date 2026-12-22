use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
};

use anyhow::{Context as _, Result, bail};

/// Repository-local variables Git exports to hooks.
const GIT_ENV: [&str; 8] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_COMMON_DIR",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_NAMESPACE",
    "GIT_PREFIX",
];

/// A checkout in which checks run.
#[derive(Debug, Clone)]
pub(super) struct Repo {
    pub(super) root: PathBuf,
    inherit_git_env: bool,
}

impl Repo {
    /// The invoking checkout. Hooks may point Git at a temporary index, so its environment is kept.
    pub(super) fn current(root: &Path) -> Self {
        Self {
            root: root.to_owned(),
            inherit_git_env: true,
        }
    }

    /// Another checkout, detached from the index and Git directory of a running hook.
    pub(super) fn isolated(root: &Path) -> Self {
        Self {
            root: root.to_owned(),
            inherit_git_env: false,
        }
    }

    fn command(&self, program: impl AsRef<OsStr>, inherit_git_env: bool) -> Command {
        let mut command = Command::new(program);
        command.current_dir(&self.root);
        if !inherit_git_env {
            for name in GIT_ENV {
                command.env_remove(name);
            }
        }
        command
    }

    pub(super) fn git_command(&self, args: &[&str]) -> Command {
        let mut command = self.command("git", self.inherit_git_env);
        command.args(args).stdin(Stdio::null());
        command
    }

    /// A build tool command, which must never write through a hook's Git environment.
    pub(super) fn tool(&self, program: impl AsRef<OsStr>) -> Command {
        self.command(program, false)
    }

    pub(super) fn git_bytes(&self, args: &[&str]) -> Result<Vec<u8>> {
        let output = self.git_command(args).output().context("failed to start git")?;
        if !output.status.success() {
            bail!(
                "git {} failed ({}): {}",
                args.join(" "),
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        Ok(output.stdout)
    }

    pub(super) fn git(&self, args: &[&str]) -> Result<String> {
        let output = String::from_utf8(self.git_bytes(args)?).context("git returned non-UTF-8 output")?;
        Ok(output.trim_end_matches(['\r', '\n']).to_owned())
    }

    fn git_paths(&self, args: &[&str]) -> Result<Vec<String>> {
        Ok(self
            .git_bytes(args)?
            .split(|byte| *byte == 0)
            .filter(|path| !path.is_empty())
            .map(|path| String::from_utf8_lossy(path).into_owned())
            .collect())
    }

    /// Paths changed between two revisions. Moves count as a deletion and an addition,
    /// so a file leaving a scope still selects it.
    pub(super) fn changed_paths(&self, base: &str, head: &str) -> Result<Vec<String>> {
        self.git_paths(&[
            "diff",
            "--no-renames",
            "--name-only",
            "-z",
            "--end-of-options",
            base,
            head,
            "--",
        ])
    }

    /// Staged paths that still exist in the index.
    pub(super) fn staged_files(&self) -> Result<Vec<String>> {
        self.git_paths(&[
            "diff",
            "--no-renames",
            "--name-only",
            "-z",
            "--cached",
            "--diff-filter=d",
        ])
    }

    /// Staged, unstaged and untracked paths.
    pub(super) fn pending_paths(&self) -> Result<Vec<String>> {
        let mut paths = self.git_paths(&["diff", "--no-renames", "--name-only", "-z", "--cached"])?;
        paths.extend(self.git_paths(&["diff", "--no-renames", "--name-only", "-z"])?);
        paths.extend(self.git_paths(&["ls-files", "--others", "--exclude-standard", "-z"])?);
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}

pub(super) fn require_success(status: ExitStatus, what: &str) -> Result<()> {
    if !status.success() {
        bail!("{what} failed ({status})");
    }
    Ok(())
}
