mod archive;
mod checks;
mod cli;
mod config;
mod download;
mod installer;
mod package;
mod prepare;
mod target;

pub use checks::CheckArgs;
pub use cli::{Cli, Command, PackageArgs, PrepareArgs, parse_args, usage_text};
pub use config::{
    BuildProfile, DesktopManifest, ProductMetadata, ServiceDependency, ServiceRelease, WorkspaceLayout,
    parse_mihomo_version_from_changelog, resolve_service_release,
};
pub use package::{PackageOutput, package};
pub use prepare::{PrepareReport, prepare};
pub use target::{TargetArch, TargetOs, TargetSpec};

use anyhow::Result;

/// Parses CLI arguments from the process environment and executes the requested command.
pub fn run_from_env() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match parse_args(&args)? {
        Some(cli) => {
            // `checks::hooks::watch_interrupts` requires a Tokio reactor and background worker
            // so Ctrl-C/SIGTERM handling keeps firing while `pre-push` validates non-HEAD commits.
            if needs_pre_push_runtime(&args) {
                let runtime = tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(1)
                    .enable_all()
                    .build()?;
                let _guard = runtime.enter();
                return run(&cli);
            }
            run(&cli)
        }
        None => {
            print!("{}", cli::usage_text());
            Ok(())
        }
    }
}

fn needs_pre_push_runtime(args: &[String]) -> bool {
    matches!(args, [cmd, sub, ..] if cmd == "check" && sub == "pre-push")
        && !args.iter().any(|arg| matches!(arg.as_str(), "-h" | "--help" | "help"))
}

/// Executes a parsed xtask command against the current workspace.
pub fn run(cli: &Cli) -> Result<()> {
    let layout = WorkspaceLayout::discover()?;
    match &cli.command {
        Command::Check(args) => checks::run(&layout.workspace_root, args)?,
        Command::Prepare(args) => {
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
            let report = runtime.block_on(prepare(&layout, args))?;
            println!(
                "Prepared {} ({}) in {} ({} updated, {} cached)",
                report.target.triple,
                report.profile.dir_name(),
                report.output_dir.display(),
                report.updated.len(),
                report.skipped.len(),
            );
        }
        Command::Package(args) => {
            let output = package(&layout, args)?;
            println!(
                "Packaged {} ({}) -> {}",
                output.target.triple,
                output.version,
                output.artifact_path.display(),
            );
            for path in output.installers {
                println!("Created {}", path.display());
            }
        }
    }
    Ok(())
}
