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
pub async fn run_from_env() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match parse_args(&args)? {
        Some(cli) => run(&cli).await,
        None => {
            print!("{}", cli::usage_text());
            Ok(())
        }
    }
}

/// Executes a parsed xtask command against the current workspace.
pub async fn run(cli: &Cli) -> Result<()> {
    let layout = WorkspaceLayout::discover()?;
    match &cli.command {
        Command::Check(args) => checks::run(&layout.workspace_root, args)?,
        Command::Prepare(args) => {
            let report = prepare(&layout, args).await?;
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
