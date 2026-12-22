use std::cell::RefCell;

use super::*;

fn args(line: &str) -> Vec<String> {
    line.split_whitespace().map(str::to_owned).collect()
}

fn action(line: &str) -> Result<Action> {
    parse_args(&args(line)).map(|parsed| parsed.0)
}

#[test]
fn rejects_ambiguous_or_empty_requests() {
    for line in [
        "",
        "unknown",
        "crate",
        "crate a a",
        "crate a --task logging",
        "scope --base a",
        "scope --all --package a",
        "validate --all --base a --head b",
        "validate --deep",
        "validate extra",
        "cross",
        "cross --target a --task test",
        "pre-push",
        "format other",
    ] {
        assert!(action(line).is_err(), "{line}");
    }
    assert_eq!(
        action("validate --base=a --head b --dry-run").ok(),
        Some(Action::Validate {
            source: Source::Range {
                base: "a".to_owned(),
                head: "b".to_owned()
            },
            options: PlanOptions::default(),
            dry_run: true,
        })
    );
}

/// Git runs the hook files directly, so nothing else notices a command they misspell.
#[test]
fn hook_files_call_supported_commands() -> Result<()> {
    let hooks = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.githooks");
    for (name, arguments, expected) in [
        ("pre-commit", "", Action::PreCommit),
        (
            "pre-push",
            "origin https://example.invalid",
            Action::PrePush {
                remote: "origin".to_owned(),
            },
        ),
    ] {
        let source = fs::read_to_string(hooks.join(name))?;
        let command = source
            .lines()
            .find_map(|line| line.strip_prefix("exec cargo xtask check "))
            .with_context(|| format!("{name} does not delegate to xtask"))?;
        assert_eq!(action(&command.replace("\"$@\"", arguments))?, expected);
        assert!(!source.contains('\r'), "{name} must use LF line endings");
    }
    Ok(())
}

#[test]
fn plans_skip_linux_packages_on_other_hosts() -> Result<()> {
    let members = plan::tests::fixture();
    let options = PlanOptions {
        all: true,
        ..PlanOptions::default()
    };
    let steps = |host| -> Result<Vec<String>> {
        let plan = plan(&members, Vec::new(), &options, host)?;
        Ok(plan_steps(&plan, desktop_package(&members)?)
            .iter()
            .map(Step::to_string)
            .collect())
    };
    let signal = "cargo test --locked -p signal".to_owned();
    assert!(!steps("windows")?.contains(&signal));
    let linux = steps("linux")?;
    assert!(linux.contains(&signal));
    assert_eq!(linux[..2], ["cargo fmt --all --check", "cargo xtask check boundaries"]);
    assert_eq!(
        linux.last().map(String::as_str),
        Some("cargo test --locked -p clash-phoenix --all-features")
    );
    Ok(())
}

/// A throwaway workspace with one commit and a matching `origin/HEAD`.
struct Fixture {
    repo: Repo,
}

impl Fixture {
    fn new(name: &str) -> Result<Self> {
        let root = std::env::temp_dir().join(format!("xtask-checks-{name}-{}", std::process::id()));
        fs::create_dir(&root)?;
        // Tests may run inside a hook, whose environment points at the real repository.
        let fixture = Self {
            repo: Repo::isolated(&root),
        };
        fixture.write(
            "Cargo.toml",
            "[workspace]\nresolver = \"2\"\nmembers = [\"desktop\", \"xtask\", \"crates/leaf\"]\n",
        )?;
        for (dir, name) in [("desktop", "app"), ("xtask", "xtask"), ("crates/leaf", "leaf")] {
            fixture.write(
                &format!("{dir}/Cargo.toml"),
                &format!(
                    "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\n[package.metadata.cvr]\nplatform = \"portable\"\n"
                ),
            )?;
            fixture.write(&format!("{dir}/src/lib.rs"), "")?;
        }
        fixture.git(&["init", "--quiet", "--initial-branch=main"])?;
        fixture.commit("base")?;
        fixture.git(&["update-ref", "refs/remotes/origin/main", "HEAD"])?;
        fixture.git(&["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/main"])?;
        Ok(fixture)
    }

    fn git(&self, args: &[&str]) -> Result<String> {
        let mut full = vec![
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgSign=false",
            "-c",
            "core.hooksPath=",
            "-c",
            "core.autocrlf=false",
        ];
        full.extend(args);
        self.repo.git(&full)
    }

    fn write(&self, path: &str, content: &str) -> Result<()> {
        let path = self.repo.root.join(path);
        fs::create_dir_all(path.parent().context("no parent")?)?;
        Ok(fs::write(path, content)?)
    }

    fn commit(&self, message: &str) -> Result<String> {
        self.git(&["add", "--all"])?;
        self.git(&["commit", "--quiet", "-m", message])?;
        self.git(&["rev-parse", "HEAD"])
    }

    /// Pushes new branches and returns the packages validated in each checkout.
    fn push(&self, commits: &[&str], fail: bool) -> Result<Vec<(PathBuf, Vec<String>)>> {
        let zero = "0".repeat(40);
        let input: String = commits
            .iter()
            .map(|commit| format!("refs/heads/topic {commit} refs/heads/topic {zero}\n"))
            .collect();
        let validated = RefCell::new(Vec::new());
        hooks::pre_push(&self.repo, "origin", &input, |repo, _, plan| {
            assert!(repo.root.join("crates/leaf/src/lib.rs").exists());
            validated.borrow_mut().push((repo.root.clone(), plan.crates.clone()));
            if fail {
                bail!("validation failed");
            }
            Ok(())
        })?;
        Ok(validated.into_inner())
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.repo.root);
    }
}

#[test]
fn pre_push_validates_head_and_rejects_differing_inputs() -> Result<()> {
    let fixture = Fixture::new("head")?;
    fixture.write("notes.md", "docs")?;
    let docs = fixture.commit("docs")?;
    assert!(fixture.push(&[&docs], false)?.is_empty());

    fixture.write("crates/leaf/src/lib.rs", "// change\n")?;
    let head = fixture.commit("leaf")?;
    fixture.write("notes.md", "unrelated edit")?;
    let validated = fixture.push(&[&head], false)?;
    assert_eq!(validated, [(fixture.repo.root.clone(), vec!["leaf".to_owned()])]);
    assert!(fixture.push(&[&head], true).is_err());

    fixture.write("crates/leaf/src/untracked.rs", "")?;
    assert!(fixture.push(&[&head], false).is_err());
    Ok(())
}

#[tokio::test]
async fn pre_push_isolates_other_commits() -> Result<()> {
    let fixture = Fixture::new("isolated")?;
    fixture.write("crates/leaf/src/lib.rs", "// first\n")?;
    let first = fixture.commit("first")?;
    fixture.write("desktop/src/lib.rs", "// second\n")?;
    let second = fixture.commit("second")?;
    assert!(fixture.push(&[&first], false).is_err());

    let validated = fixture.push(&[&first, &second], false)?;
    assert_eq!(validated.len(), 2);
    assert_eq!(validated[0].0, fixture.repo.root);
    assert_ne!(validated[1].0, fixture.repo.root);
    assert!(!validated[1].0.exists());
    assert!(fixture.push(&[&first, &second], true).is_err());
    assert_eq!(
        fixture
            .git(&["worktree", "list", "--porcelain"])?
            .matches("worktree ")
            .count(),
        1
    );

    fixture.write("xtask/src/checks/plan.rs", "")?;
    let rules = fixture.commit("rules")?;
    assert!(fixture.push(&[&first, &rules], false).is_err());
    Ok(())
}

#[test]
fn pre_commit_checks_the_index_without_changing_it() -> Result<()> {
    let fixture = Fixture::new("commit")?;
    let (bad, good) = ("fn  main( ) {}\n", "fn main() {}\n");
    for (staged, unstaged, passes) in [(bad, good, false), (good, bad, true)] {
        fixture.write("desktop/src/main.rs", staged)?;
        fixture.git(&["add", "desktop/src/main.rs"])?;
        fixture.write("desktop/src/main.rs", unstaged)?;
        let index = fixture.git(&["ls-files", "--stage"])?;
        match hooks::pre_commit(&fixture.repo) {
            Ok(()) => assert!(passes),
            Err(error) => assert!(!passes && error.to_string().contains("not formatted"), "{error:#}"),
        }
        assert_eq!(fixture.git(&["ls-files", "--stage"])?, index);
        assert_eq!(
            fs::read_to_string(fixture.repo.root.join("desktop/src/main.rs"))?,
            unstaged
        );
    }
    fixture.write("Changelog.md", "<details>\n- Windows a\n- b\n</details>\n")?;
    fixture.git(&["add", "Changelog.md"])?;
    assert!(hooks::pre_commit(&fixture.repo).is_err());
    Ok(())
}

#[test]
fn installing_hooks_replaces_only_husky() -> Result<()> {
    let fixture = Fixture::new("install")?;
    // Local values keep the test independent of the user's global configuration.
    let get = || fixture.repo.git(&["config", "--local", "--get", "core.hooksPath"]);
    fixture.repo.git(&["config", "--local", "core.hooksPath", "custom"])?;
    assert!(hooks::install(&fixture.repo, false).is_err());
    assert_eq!(get()?, "custom");
    fixture.repo.git(&["config", "--local", "core.hooksPath", ".husky/_"])?;
    hooks::install(&fixture.repo, true)?;
    assert_eq!(get()?, ".husky/_");
    hooks::install(&fixture.repo, false)?;
    assert_eq!(get()?, ".githooks");
    Ok(())
}
