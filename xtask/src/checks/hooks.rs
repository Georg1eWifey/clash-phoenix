//! Git hook entry points. Hooks inspect content and never modify the index.

use std::{
    collections::BTreeMap,
    fs,
    io::Write as _,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use anyhow::{Context as _, Result, bail};

use super::{
    changelog,
    plan::{DesktopScope, Member, Plan, PlanOptions, is_rust_input, plan, workspace},
    repo::Repo,
};

/// Files whose content defines validation, so one binary cannot vouch for another version.
const VALIDATION_RULES: [&str; 5] = [
    ".cargo",
    ".githooks",
    "rust-toolchain.toml",
    "xtask/src/checks",
    "xtask/src/checks.rs",
];

/// Checks the staged content, which may differ from the working tree.
pub(super) fn pre_commit(repo: &Repo) -> Result<()> {
    let staged = repo.staged_files()?;
    let mut unformatted = Vec::new();
    for path in staged.iter().filter(|path| path.ends_with(".rs")) {
        if !is_formatted(repo, &staged_content(repo, path)?).with_context(|| format!("cannot format {path}"))? {
            unformatted.push(path.as_str());
        }
    }
    if !unformatted.is_empty() {
        bail!(
            "Staged Rust files are not formatted; run `cargo xtask check format --fix` and stage the result:\n  {}",
            unformatted.join("\n  ")
        );
    }
    if staged.iter().any(|path| path == changelog::FILE) {
        let content = staged_content(repo, changelog::FILE)?;
        changelog::check(&String::from_utf8(content).context("the staged changelog is not UTF-8")?)?;
    }
    Ok(())
}

fn staged_content(repo: &Repo, path: &str) -> Result<Vec<u8>> {
    repo.git_bytes(&["cat-file", "blob", &format!(":{path}")])
}

/// Compares output, because `rustfmt --check` exits successfully for any input on stdin.
fn is_formatted(repo: &Repo, source: &[u8]) -> Result<bool> {
    let mut child = repo
        .tool("rustfmt")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("failed to start rustfmt")?;
    // rustfmt reads all of stdin before writing, so this cannot deadlock.
    child
        .stdin
        .take()
        .context("rustfmt stdin is unavailable")?
        .write_all(source)?;
    let output = child.wait_with_output()?;
    if !output.status.success() {
        bail!("{}", String::from_utf8_lossy(&output.stderr).trim());
    }
    let normalize = |text: &[u8]| String::from_utf8_lossy(text).replace("\r\n", "\n");
    Ok(normalize(&output.stdout) == normalize(source))
}

#[derive(Debug, PartialEq, Eq)]
struct RefUpdate {
    reference: String,
    local: String,
    remote: String,
}

fn is_zero(sha: &str) -> bool {
    sha.bytes().all(|byte| byte == b'0')
}

/// Parses the pre-push protocol, dropping deletions and updates without new content.
fn parse_updates(input: &str) -> Result<Vec<RefUpdate>> {
    let is_sha =
        |sha: &str| matches!(sha.len(), 40 | 64) && sha.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
    let mut updates = Vec::new();
    for line in input.lines().filter(|line| !line.is_empty()) {
        let fields: Vec<&str> = line.split(' ').collect();
        let [reference, local, remote_ref, remote] = fields[..] else {
            bail!("Invalid pre-push ref update");
        };
        if reference.is_empty()
            || remote_ref.is_empty()
            || !is_sha(local)
            || !is_sha(remote)
            || local.len() != remote.len()
        {
            bail!("Invalid pre-push ref update");
        }
        if !is_zero(local) && local != remote {
            updates.push(RefUpdate {
                reference: reference.to_owned(),
                local: local.to_owned(),
                remote: remote.to_owned(),
            });
        }
    }
    Ok(updates)
}

fn tracking_ref(repo: &Repo, name: &str) -> Result<Option<String>> {
    let name = name.strip_prefix("refs/remotes/").unwrap_or(name);
    let output = repo
        .git_command(&["show-ref", "--verify", "--hash", &format!("refs/remotes/{name}")])
        .output()
        .context("unable to resolve remote tracking ref")?;
    Ok(output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned()))
}

/// Base of a branch the remote does not have yet: its stack parent or the default branch.
fn new_branch_base(repo: &Repo, update: &RefUpdate, remote: &str) -> Result<String> {
    let reference = if update.reference == "HEAD" {
        repo.git(&["rev-parse", "--symbolic-full-name", "HEAD"])?
    } else {
        update.reference.clone()
    };
    let fallback = format!("{remote}/HEAD");
    let parent = match reference.strip_prefix("refs/heads/") {
        Some(branch) => repo.git(&[
            "config",
            "--default",
            &fallback,
            "--get",
            &format!("branch.{branch}.stackParent"),
        ])?,
        None => fallback.clone(),
    };
    let mut base = tracking_ref(repo, &parent)?;
    if base.is_none() && parent != fallback {
        eprintln!("Stack parent not found; using the remote default branch.");
        base = tracking_ref(repo, &fallback)?;
    }
    let base = base.with_context(|| {
        format!("Remote default branch not found; run `git remote set-head {remote} --auto` to update its tracking ref")
    })?;
    repo.git(&["merge-base", &update.local, &base])
}

/// Finds a pending file that would make local validation differ from the pushed commit.
fn differing_input<'a>(members: &[Member], rust: &[String], pending: &'a [String]) -> Result<Option<&'a str>> {
    let options = PlanOptions::default();
    let host = std::env::consts::OS;
    let desktop_only = !plan(members, rust.to_vec(), &options, host)?.boundaries;
    for path in pending.iter().filter(|path| is_rust_input(path)) {
        if path.starts_with(".github/workflows/") || path.ends_with(".md") {
            continue;
        }
        if !desktop_only || plan(members, vec![path.clone()], &options, host)?.desktop != DesktopScope::None {
            return Ok(Some(path));
        }
    }
    Ok(None)
}

struct Change {
    commit: String,
    paths: Vec<String>,
}

/// Groups pushed paths by the tree to validate. HEAD comes first and uses the working checkout.
fn pushed_changes(repo: &Repo, updates: &[RefUpdate], remote: &str, head: &str) -> Result<Vec<Change>> {
    let mut changes = vec![Change {
        commit: head.to_owned(),
        paths: Vec::new(),
    }];
    let mut trees = BTreeMap::<String, usize>::new();
    for update in updates {
        let base = if is_zero(&update.remote) {
            new_branch_base(repo, update, remote)?
        } else {
            update.remote.clone()
        };
        let commit = repo.git(&["rev-parse", "--verify", &format!("{}^{{commit}}", update.local)])?;
        let paths = repo.changed_paths(&base, &commit)?;
        let index = if commit == head {
            0
        } else {
            let tree = repo.git(&["rev-parse", &format!("{commit}^{{tree}}")])?;
            *trees.entry(tree).or_insert_with(|| {
                changes.push(Change {
                    commit,
                    paths: Vec::new(),
                });
                changes.len() - 1
            })
        };
        changes[index].paths.extend(paths);
    }
    for change in &mut changes {
        change.paths.sort();
        change.paths.dedup();
    }
    Ok(changes)
}

/// Validates every pushed commit. `validate` runs a plan in the given checkout.
pub(super) fn pre_push(
    repo: &Repo,
    remote: &str,
    input: &str,
    validate: impl Fn(&Repo, &[Member], &Plan) -> Result<()>,
) -> Result<()> {
    let updates = parse_updates(input)?;
    if updates.is_empty() {
        return Ok(());
    }
    let head = repo.git(&["rev-parse", "HEAD"])?;
    let mut worktree = None;
    for change in pushed_changes(repo, &updates, remote, &head)? {
        let rust: Vec<String> = change.paths.into_iter().filter(|path| is_rust_input(path)).collect();
        if rust.is_empty() {
            continue;
        }
        let commit = change.commit;
        let options = PlanOptions::default();
        if commit == head {
            let members = workspace(repo)?;
            if let Some(path) = differing_input(&members, &rust, &repo.pending_paths()?)? {
                bail!("Validation input differs from the pushed commit: {path}");
            }
            println!("Validating {commit}");
            validate(repo, &members, &plan(&members, rust, &options, std::env::consts::OS)?)?;
            continue;
        }
        if updates.len() == 1 {
            bail!("Check out the pushed commit before validating its changes.");
        }
        let mut diff = vec!["diff", "--name-only", &head, &commit, "--"];
        diff.extend(VALIDATION_RULES);
        if !repo.git(&diff)?.is_empty() {
            bail!("Different validation rules at {commit}; push it separately from its own checkout.");
        }
        let worktree = match &mut worktree {
            Some(worktree) => worktree,
            slot => slot.insert(Worktree::create(&repo.root, &commit)?),
        };
        let checkout = worktree.switch(&commit)?;
        println!("Validating {commit}");
        let members = workspace(checkout)?;
        let result = validate(
            checkout,
            &members,
            &plan(&members, rust, &options, std::env::consts::OS)?,
        );
        worktree.interrupted()?;
        result?;
    }
    worktree.map_or(Ok(()), Worktree::remove)
}

/// Temporary detached worktree, removed on every exit path.
struct Worktree {
    owner: Repo,
    checkout: Repo,
    interrupted: Arc<AtomicBool>,
    removed: bool,
}

impl Worktree {
    fn create(root: &Path, commit: &str) -> Result<Self> {
        let interrupted = Arc::new(AtomicBool::new(false));
        watch_interrupts(&interrupted)?;
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos();
        let directory = std::env::temp_dir().join(format!("phoenix-push-{}-{nonce}", std::process::id()));
        create_private_dir(&directory)?;
        // The owner drops the hook's environment: creation must not write through its index.
        let worktree = Self {
            owner: Repo::isolated(root),
            checkout: Repo::isolated(&directory),
            interrupted,
            removed: false,
        };
        let path = worktree.path()?;
        worktree
            .owner
            .git(&["worktree", "add", "--quiet", "--detach", path, commit])?;
        Ok(worktree)
    }

    fn path(&self) -> Result<&str> {
        self.checkout
            .root
            .to_str()
            .context("the temporary directory is not valid UTF-8")
    }

    fn switch(&self, commit: &str) -> Result<&Repo> {
        self.interrupted()?;
        self.checkout.git(&["switch", "--quiet", "--detach", commit])?;
        if self.checkout.git(&["rev-parse", "HEAD"])? != commit || !self.checkout.pending_paths()?.is_empty() {
            bail!("Expected a clean checkout of {commit}");
        }
        Ok(&self.checkout)
    }

    fn interrupted(&self) -> Result<()> {
        if self.interrupted.load(Ordering::SeqCst) {
            bail!("Validation interrupted");
        }
        Ok(())
    }

    fn cleanup(&mut self) -> Result<()> {
        if std::mem::replace(&mut self.removed, true) {
            return Ok(());
        }
        if self.checkout.root.join(".git").exists() {
            self.owner.git(&["worktree", "remove", "--force", self.path()?])?;
        } else if self.checkout.root.exists() {
            fs::remove_dir(&self.checkout.root)?;
        }
        Ok(())
    }

    fn remove(mut self) -> Result<()> {
        self.cleanup()
    }
}

impl Drop for Worktree {
    fn drop(&mut self) {
        if let Err(error) = self.cleanup() {
            eprintln!("Failed to remove {}: {error:#}", self.checkout.root.display());
        }
    }
}

fn create_private_dir(path: &Path) -> Result<()> {
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder
        .create(path)
        .with_context(|| format!("failed to create {}", path.display()))
}

/// Keeps termination signals from ending the process before the worktree is removed.
/// Child processes still receive them, which ends the running check.
fn watch_interrupts(interrupted: &Arc<AtomicBool>) -> Result<()> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        for kind in [SignalKind::interrupt(), SignalKind::terminate()] {
            let mut stream = signal(kind)?;
            let flag = Arc::clone(interrupted);
            tokio::spawn(async move {
                while stream.recv().await.is_some() {
                    flag.store(true, Ordering::SeqCst);
                }
            });
        }
    }
    #[cfg(windows)]
    {
        let mut stream = tokio::signal::windows::ctrl_c()?;
        let flag = Arc::clone(interrupted);
        tokio::spawn(async move {
            while stream.recv().await.is_some() {
                flag.store(true, Ordering::SeqCst);
            }
        });
    }
    Ok(())
}

/// Points this clone at `.githooks`, leaving any custom hook setup alone.
pub(super) fn install(repo: &Repo, dry_run: bool) -> Result<()> {
    let output = repo
        .git_command(&["config", "--show-scope", "--get", "core.hooksPath"])
        .output()
        .context("failed to start git")?;
    let configured = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    match output.status.code() {
        Some(0) if configured == "local\t.githooks" => {
            println!("Git hooks are already installed");
            return Ok(());
        }
        // Earlier releases used Husky.
        Some(0) if matches!(configured.as_str(), "local\t.husky/_" | "local\t.husky") => {}
        Some(0) => bail!(
            "Keeping the configured core.hooksPath ({})",
            configured.replace('\t', ": ")
        ),
        Some(1) => {
            let hooks = PathBuf::from(repo.git(&["rev-parse", "--git-path", "hooks"])?);
            let hooks = repo.root.join(hooks);
            let custom = hooks.is_dir()
                && fs::read_dir(&hooks)?
                    .filter_map(Result::ok)
                    .any(|entry| !entry.file_name().to_string_lossy().ends_with(".sample"));
            if custom {
                bail!("Keeping existing Git hooks in {}", hooks.display());
            }
        }
        _ => bail!("git config failed: {}", String::from_utf8_lossy(&output.stderr).trim()),
    }
    println!("git config --local core.hooksPath .githooks");
    if !dry_run {
        repo.git(&["config", "--local", "core.hooksPath", ".githooks"])?;
    }
    Ok(())
}
