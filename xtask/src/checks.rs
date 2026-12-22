//! Local validation, shared by developers, Git hooks and CI.

mod changelog;
mod guardrails;
mod hooks;
mod plan;
mod repo;

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt, fs, io,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, Result, bail};

use plan::{DesktopScope, FormatScope, Member, Plan, PlanOptions, desktop_package, plan, workspace};
use repo::{Repo, require_success};

const LOGGING_CHECK: &str = "clash-verge-logging-check";
const LOGGING_CHECK_SOURCE: &str = "https://github.com/clash-verge-rev/clash-verge-logging-check.git";

const USAGE: &str = "\
Usage: cargo xtask check <COMMAND>

Planning (pending changes unless a selection is given):
  scope [SELECTION] [--deep] [--output FILE]
                            Print the validation plan as JSON
  validate [SELECTION] [--dry-run]
                            Run the plan on this host

  SELECTION: --base REV --head REV | --all | --package NAME

Individual checks:
  crate NAME... [--task check|clippy|test] [--dry-run]
                            Validate packages independently
  crates [--dry-run]        Validate every package this host supports
  desktop [--task check|clippy|test|logging] [--dry-run]
                            Validate the application package
  boundaries                Check workspace dependency direction and platforms
  guardrails                Check application source rules
  locales                   Check that app languages define the same keys
  format [workspace|desktop] [--fix]
                            Check or apply rustfmt
  changelog [--fix]         Check or apply platform grouping
  cross --target TRIPLE [--task check|clippy] [--dry-run]
                            Check the workspace for a target, denying warnings

Git hooks:
  install-hooks [--dry-run] Set core.hooksPath to .githooks for this clone
  pre-commit                Check staged Rust formatting and changelog grouping
  pre-push REMOTE           Validate the ref updates supplied by Git on stdin
";

/// Arguments for `xtask check`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckArgs(Action);

#[derive(Debug, Clone, PartialEq, Eq)]
enum Action {
    Help,
    Scope {
        source: Source,
        options: PlanOptions,
        output: Option<PathBuf>,
    },
    Validate {
        source: Source,
        options: PlanOptions,
        dry_run: bool,
    },
    Crate {
        names: Vec<String>,
        task: Option<Task>,
        dry_run: bool,
    },
    Crates {
        dry_run: bool,
    },
    Desktop {
        task: Option<Task>,
        dry_run: bool,
    },
    Boundaries,
    Guardrails,
    Locales,
    Format {
        scope: FormatScope,
        fix: bool,
    },
    Changelog {
        fix: bool,
    },
    Cross {
        target: String,
        task: Task,
        dry_run: bool,
    },
    InstallHooks {
        dry_run: bool,
    },
    PreCommit,
    PrePush {
        remote: String,
    },
}

/// Where the changed paths of a plan come from.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Source {
    Pending,
    Range {
        base: String,
        head: String,
    },
    /// An explicit selection, independent of changes.
    Explicit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Task {
    Check,
    Clippy,
    Test,
    Logging,
}

const PACKAGE_TASKS: [Task; 3] = [Task::Check, Task::Clippy, Task::Test];

impl Task {
    fn parse(value: &str) -> Result<Self> {
        Ok(match value {
            "check" => Self::Check,
            "clippy" => Self::Clippy,
            "test" => Self::Test,
            "logging" => Self::Logging,
            other => bail!("unknown task `{other}`"),
        })
    }
}

#[derive(Default)]
struct Flags {
    switches: BTreeSet<&'static str>,
    values: BTreeMap<&'static str, String>,
    positionals: Vec<String>,
}

impl Flags {
    fn parse(args: &[String], switches: &[&'static str], values: &[&'static str]) -> Result<Self> {
        let mut flags = Self::default();
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            let (name, inline) = arg
                .split_once('=')
                .map_or((arg.as_str(), None), |(name, value)| (name, Some(value)));
            if let Some(name) = values.iter().find(|known| **known == name) {
                let value = inline
                    .or_else(|| args.next().map(String::as_str))
                    .filter(|value| !value.is_empty() && !value.starts_with('-'))
                    .with_context(|| format!("{name} requires a value"))?;
                if flags.values.insert(name, value.to_owned()).is_some() {
                    bail!("{name} was given more than once");
                }
            } else if let Some(name) = switches.iter().find(|known| *known == arg) {
                flags.switches.insert(name);
            } else if arg.starts_with('-') {
                bail!("unexpected option `{arg}`\n\n{USAGE}");
            } else {
                flags.positionals.push(arg.clone());
            }
        }
        Ok(flags)
    }

    fn has(&self, name: &str) -> bool {
        self.switches.contains(name)
    }

    fn task(&self) -> Result<Option<Task>> {
        self.values.get("--task").map(|task| Task::parse(task)).transpose()
    }

    /// Takes the arguments of a command that expects at most `max` positionals.
    fn positionals(&mut self, max: usize) -> Result<Vec<String>> {
        if let Some(extra) = self.positionals.get(max) {
            bail!("unexpected argument `{extra}`\n\n{USAGE}");
        }
        Ok(std::mem::take(&mut self.positionals))
    }

    fn selection(&mut self) -> Result<(Source, PlanOptions)> {
        let base = self.values.remove("--base");
        let head = self.values.remove("--head");
        let options = PlanOptions {
            all: self.has("--all"),
            package: self.values.remove("--package"),
            deep: self.has("--deep"),
        };
        let explicit = options.all || options.package.is_some();
        let source = match (base, head) {
            (Some(base), Some(head)) if !explicit => Source::Range { base, head },
            (None, None) if explicit && !(options.all && options.package.is_some()) => Source::Explicit,
            (None, None) if !explicit => Source::Pending,
            _ => bail!("Use --base REV --head REV, --all or --package NAME"),
        };
        Ok((source, options))
    }
}

/// Parses the arguments after `check`.
pub(crate) fn parse_args(args: &[String]) -> Result<CheckArgs> {
    let is_help = |arg: &String| matches!(arg.as_str(), "-h" | "--help" | "help");
    let Some((command, rest)) = args.split_first() else {
        bail!("Expected a check to run\n\n{USAGE}");
    };
    if is_help(command) || rest.iter().any(is_help) {
        return Ok(CheckArgs(Action::Help));
    }
    parse_action(command, rest).map(CheckArgs)
}

fn parse_action(command: &str, args: &[String]) -> Result<Action> {
    let (switches, values, max): (&[&'static str], &[&'static str], usize) = match command {
        "scope" => (&["--all", "--deep"], &["--base", "--head", "--package", "--output"], 0),
        "validate" => (&["--all", "--dry-run"], &["--base", "--head", "--package"], 0),
        "crate" => (&["--dry-run"], &["--task"], usize::MAX),
        "desktop" => (&["--dry-run"], &["--task"], 0),
        "crates" | "install-hooks" => (&["--dry-run"], &[], 0),
        "cross" => (&["--dry-run"], &["--target", "--task"], 0),
        "format" => (&["--fix"], &[], 1),
        "changelog" => (&["--fix"], &[], 0),
        "boundaries" | "guardrails" | "locales" | "pre-commit" => (&[], &[], 0),
        // Git also passes the remote URL, which is not needed.
        "pre-push" => (&[], &[], 2),
        other => bail!("unknown check `{other}`\n\n{USAGE}"),
    };
    let mut flags = Flags::parse(args, switches, values)?;
    let positionals = flags.positionals(max)?;
    let dry_run = flags.has("--dry-run");
    let fix = flags.has("--fix");
    Ok(match command {
        "scope" => {
            let (source, options) = flags.selection()?;
            Action::Scope {
                source,
                options,
                output: flags.values.remove("--output").map(PathBuf::from),
            }
        }
        "validate" => {
            let (source, options) = flags.selection()?;
            Action::Validate {
                source,
                options,
                dry_run,
            }
        }
        "crate" => {
            let task = flags.task()?;
            if positionals.is_empty() || positionals.iter().collect::<BTreeSet<_>>().len() != positionals.len() {
                bail!("Expected one or more unique package names");
            }
            if task == Some(Task::Logging) {
                bail!("the logging task only applies to the application package");
            }
            Action::Crate {
                names: positionals,
                task,
                dry_run,
            }
        }
        "crates" => Action::Crates { dry_run },
        "desktop" => Action::Desktop {
            task: flags.task()?,
            dry_run,
        },
        "boundaries" => Action::Boundaries,
        "guardrails" => Action::Guardrails,
        "locales" => Action::Locales,
        "format" => Action::Format {
            scope: match positionals.first().map(String::as_str) {
                None | Some("workspace") => FormatScope::Workspace,
                Some("desktop") => FormatScope::Desktop,
                Some(other) => bail!("unknown format scope `{other}`"),
            },
            fix,
        },
        "changelog" => Action::Changelog { fix },
        "cross" => Action::Cross {
            target: flags
                .values
                .remove("--target")
                .context("cross requires --target TRIPLE")?,
            task: match flags.task()? {
                None => Task::Check,
                Some(task @ (Task::Check | Task::Clippy)) => task,
                Some(_) => bail!("cross only supports the check and clippy tasks"),
            },
            dry_run,
        },
        "install-hooks" => Action::InstallHooks { dry_run },
        "pre-commit" => Action::PreCommit,
        _ => Action::PrePush {
            remote: positionals
                .into_iter()
                .next()
                .context("Expected a remote from the Git pre-push hook")?,
        },
    })
}

/// One unit of validation work.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Step {
    Boundaries,
    Guardrails,
    Locales,
    Cargo(Vec<String>),
    Logging,
}

impl fmt::Display for Step {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Boundaries => formatter.write_str("cargo xtask check boundaries"),
            Self::Guardrails => formatter.write_str("cargo xtask check guardrails"),
            Self::Locales => formatter.write_str("cargo xtask check locales"),
            Self::Cargo(args) => write!(formatter, "cargo {}", args.join(" ")),
            Self::Logging => formatter.write_str("cargo xtask check desktop --task logging"),
        }
    }
}

fn cargo(args: &[&str]) -> Step {
    Step::Cargo(args.iter().map(|arg| (*arg).to_owned()).collect())
}

fn clippy(package: &str) -> Step {
    cargo(&[
        "clippy",
        "--locked",
        "-p",
        package,
        "--no-deps",
        "--all-targets",
        "--all-features",
        "--",
        "-D",
        "warnings",
    ])
}

fn package_step(package: &str, task: Task) -> Step {
    match task {
        // Default features on their own expose features borrowed from other members.
        Task::Check => cargo(&["check", "--locked", "-p", package]),
        Task::Clippy => clippy(package),
        Task::Test => cargo(&["test", "--locked", "-p", package]),
        Task::Logging => Step::Logging,
    }
}

fn desktop_step(package: &str, task: Task) -> Step {
    match task {
        Task::Test => cargo(&["test", "--locked", "-p", package, "--all-features"]),
        other => package_step(package, other),
    }
}

fn desktop_steps(package: &str) -> Vec<Step> {
    let mut steps = vec![Step::Guardrails, Step::Locales];
    steps.extend(PACKAGE_TASKS.map(|task| desktop_step(package, task)));
    steps
}

fn format_step(scope: FormatScope, desktop: &str, fix: bool) -> Step {
    let mut args = match scope {
        FormatScope::Workspace => vec!["fmt", "--all"],
        FormatScope::Desktop => vec!["fmt", "-p", desktop],
    };
    if !fix {
        args.push("--check");
    }
    cargo(&args)
}

/// Orders the work of a plan that this host can run.
fn plan_steps(plan: &Plan, desktop: &str) -> Vec<Step> {
    let mut steps = Vec::new();
    steps.extend(plan.format.map(|scope| format_step(scope, desktop, false)));
    if plan.boundaries {
        steps.push(Step::Boundaries);
    }
    for package in plan.crates.iter().filter(|name| !plan.unavailable.contains(name)) {
        steps.extend(PACKAGE_TASKS.map(|task| package_step(package, task)));
    }
    match plan.local_desktop {
        DesktopScope::Validate => steps.extend(desktop_steps(desktop)),
        DesktopScope::Check => steps.push(desktop_step(desktop, Task::Check)),
        DesktopScope::None => {}
    }
    steps
}

fn run_step(repo: &Repo, step: &Step, dry_run: bool) -> Result<()> {
    println!("{step}");
    if dry_run {
        return Ok(());
    }
    match step {
        Step::Boundaries => {
            plan::check_boundaries(&workspace(repo)?)?;
            println!("Crate boundaries: no violations");
            Ok(())
        }
        Step::Guardrails => guardrails::check_sources(&repo.root),
        Step::Locales => guardrails::check_locales(&repo.root),
        Step::Cargo(args) => {
            let status = repo
                .tool("cargo")
                .args(args)
                .status()
                .context("failed to start cargo")?;
            require_success(status, &step.to_string())
        }
        Step::Logging => check_logging(repo),
    }
}

/// Runs the project logging linter, installed under `target/` instead of the user's Cargo home.
fn check_logging(repo: &Repo) -> Result<()> {
    let tools = repo.root.join("target/xtask-tools");
    let status = repo
        .tool("cargo")
        .args(["install", "--git", LOGGING_CHECK_SOURCE, "--root"])
        .arg(&tools)
        .status()
        .context("failed to start cargo install")?;
    require_success(status, "installing the logging check")?;
    let binary = tools
        .join("bin")
        .join(format!("{LOGGING_CHECK}{}", std::env::consts::EXE_SUFFIX));
    let status = repo
        .tool(binary)
        .current_dir(repo.root.join("desktop"))
        .status()
        .with_context(|| format!("failed to start {LOGGING_CHECK}"))?;
    require_success(status, LOGGING_CHECK)
}

fn run_plan(repo: &Repo, plan: &Plan, desktop: &str, dry_run: bool) -> Result<()> {
    if plan.format.is_none() {
        println!("No Rust changes");
        return Ok(());
    }
    println!("Host: {}; other platforms require CI", plan.host);
    for package in &plan.unavailable {
        println!("{package} requires Linux; not run");
    }
    for step in plan_steps(plan, desktop) {
        run_step(repo, &step, dry_run)?;
    }
    Ok(())
}

fn require_supported(members: &[Member], name: &str) -> Result<()> {
    let options = PlanOptions {
        package: Some(name.to_owned()),
        ..PlanOptions::default()
    };
    if !plan(members, Vec::new(), &options, std::env::consts::OS)?
        .unavailable
        .is_empty()
    {
        bail!("{name} requires Linux");
    }
    Ok(())
}

/// Runs packages separately, reporting every failure instead of stopping at the first.
fn run_packages(repo: &Repo, names: &[String], tasks: &[Task], dry_run: bool) -> Result<()> {
    let grouped = std::env::var_os("GITHUB_ACTIONS").is_some();
    let mut failed = Vec::new();
    for name in names {
        if grouped {
            println!("::group::{name}");
        }
        for task in tasks {
            if let Err(error) = run_step(repo, &package_step(name, *task), dry_run) {
                eprintln!("{error:#}");
                failed.push(name.as_str());
                break;
            }
        }
        if grouped {
            println!("::endgroup::");
        }
    }
    if !failed.is_empty() {
        bail!("Validation failed: {}", failed.join(", "));
    }
    Ok(())
}

fn resolve_plan(repo: &Repo, members: &[Member], source: &Source, options: &PlanOptions) -> Result<Plan> {
    let paths = match source {
        Source::Pending => repo.pending_paths()?,
        Source::Range { base, head } => repo.changed_paths(base, head)?,
        Source::Explicit => Vec::new(),
    };
    plan(members, paths, options, std::env::consts::OS)
}

fn selected_tasks(task: Option<&Task>) -> &[Task] {
    task.map_or(&PACKAGE_TASKS, std::slice::from_ref)
}

/// Runs a parsed check in the workspace at `root`.
pub(crate) fn run(root: &Path, args: &CheckArgs) -> Result<()> {
    let repo = Repo::current(root);
    match &args.0 {
        Action::Help => {
            print!("{USAGE}");
            Ok(())
        }
        Action::Scope {
            source,
            options,
            output,
        } => {
            let plan = resolve_plan(&repo, &workspace(&repo)?, source, options)?;
            let json = serde_json::to_string(&plan)?;
            match output {
                Some(path) => {
                    fs::write(path, json + "\n").with_context(|| format!("failed to write {}", path.display()))
                }
                None => {
                    println!("{json}");
                    Ok(())
                }
            }
        }
        Action::Validate {
            source,
            options,
            dry_run,
        } => {
            let members = workspace(&repo)?;
            let plan = resolve_plan(&repo, &members, source, options)?;
            run_plan(&repo, &plan, desktop_package(&members)?, *dry_run)
        }
        Action::Crate { names, task, dry_run } => {
            let members = workspace(&repo)?;
            for name in names {
                require_supported(&members, name)?;
            }
            run_packages(&repo, names, selected_tasks(task.as_ref()), *dry_run)
        }
        Action::Crates { dry_run } => {
            let options = PlanOptions {
                all: true,
                ..PlanOptions::default()
            };
            let plan = resolve_plan(&repo, &workspace(&repo)?, &Source::Explicit, &options)?;
            for package in &plan.unavailable {
                println!("{package} requires Linux; not run");
            }
            let mut names = plan.crates;
            names.retain(|name| !plan.unavailable.contains(name));
            run_packages(&repo, &names, &PACKAGE_TASKS, *dry_run)
        }
        Action::Desktop { task, dry_run } => {
            let members = workspace(&repo)?;
            let package = desktop_package(&members)?;
            let steps = task.map_or_else(|| desktop_steps(package), |task| vec![desktop_step(package, task)]);
            steps.iter().try_for_each(|step| run_step(&repo, step, *dry_run))
        }
        Action::Boundaries => run_step(&repo, &Step::Boundaries, false),
        Action::Guardrails => run_step(&repo, &Step::Guardrails, false),
        Action::Locales => run_step(&repo, &Step::Locales, false),
        Action::Format { scope, fix } => {
            let members = workspace(&repo)?;
            run_step(&repo, &format_step(*scope, desktop_package(&members)?, *fix), false)
        }
        Action::Changelog { fix: true } => changelog::fix(root),
        Action::Changelog { fix: false } => {
            let path = root.join(changelog::FILE);
            let text = fs::read_to_string(&path).with_context(|| format!("failed to read {}", path.display()))?;
            changelog::check(&text)
        }
        Action::Cross { target, task, dry_run } => check_cross(&repo, target, *task, *dry_run),
        Action::InstallHooks { dry_run } => hooks::install(&repo, *dry_run),
        Action::PreCommit => hooks::pre_commit(&repo),
        Action::PrePush { remote } => hooks::pre_push(
            &repo,
            remote,
            &io::read_to_string(io::stdin())?,
            |checkout, members, plan| run_plan(checkout, plan, desktop_package(members)?, false),
        ),
    }
}

fn check_cross(repo: &Repo, target: &str, task: Task, dry_run: bool) -> Result<()> {
    let mut args = vec!["check", "--locked", "--target", target, "--workspace", "--all-features"];
    if task == Task::Clippy {
        args[0] = "clippy";
        args.push("--all-targets");
    }
    println!("RUSTFLAGS=\"-D warnings\" cargo {}", args.join(" "));
    if dry_run {
        return Ok(());
    }
    let status = repo
        .tool("cargo")
        .args(args)
        .env("RUSTFLAGS", "-D warnings")
        .status()
        .context("failed to start cargo")?;
    require_success(status, "cross check")
}

#[cfg(test)]
mod tests;
