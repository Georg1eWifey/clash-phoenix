use anyhow::{Result, bail};

use crate::checks::{self, CheckArgs};

/// Parsed top-level xtask invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cli {
    pub command: Command,
}

/// Supported xtask subcommands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Prepare(PrepareArgs),
    Package(PackageArgs),
    Check(CheckArgs),
}

/// Arguments for `xtask prepare`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PrepareArgs {
    /// Place artifacts into the `release` profile directory instead of `debug`.
    pub release: bool,
    /// Optional explicit Rust target triple.
    pub target: Option<String>,
    /// Re-download and overwrite cached artifacts.
    pub force: bool,
}

/// Arguments for `xtask package`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PackageArgs {
    /// Generate installers with platform packaging tools.
    pub installer: bool,
    /// Optional explicit Rust target triple.
    pub target: Option<String>,
}

/// Returns human-readable CLI usage text.
pub const fn usage_text() -> &'static str {
    concat!(
        "Usage:\n",
        "  cargo run -p xtask -- prepare [--release] [--target TRIPLE] [--force]\n",
        "  cargo run -p xtask -- package [--target TRIPLE] [--installer]\n",
        "  cargo xtask check <COMMAND> [OPTIONS]\n",
        "\n",
        "Commands:\n",
        "  prepare   Download, verify, and stage core, service binaries, and resources\n",
        "            into target/[<triple>/]<debug|release> alongside `clash-phoenix`.\n",
        "  package   Package built release artifacts and resources into a portable\n",
        "            Windows .zip, Linux .tar.gz, or macOS .app bundle.\n",
        "  check     Plan and run validation and Git hooks; see `check --help`.\n",
        "\n",
        "Options:\n",
        "  --installer         Also create a setup executable, deb/rpm, or disk image\n",
        "  --release           Target the `release` profile directory (prepare only)\n",
        "  --target <TRIPLE>   Explicit Rust target triple (e.g. x86_64-pc-windows-msvc)\n",
        "  --force, -f         Re-download and overwrite existing files (prepare only)\n",
        "  --help, -h          Show this help message\n",
    )
}

/// Parses CLI arguments (excluding the binary name). Returns `Ok(None)` when help is requested.
pub fn parse_args(args: &[String]) -> Result<Option<Cli>> {
    let Some((first, rest)) = args.split_first() else {
        return Ok(None);
    };
    if is_help_flag(first) {
        return Ok(None);
    }

    let command = match first.as_str() {
        "prepare" => match parse_prepare_args(rest)? {
            Some(parsed) => Command::Prepare(parsed),
            None => return Ok(None),
        },
        "package" => match parse_package_args(rest)? {
            Some(parsed) => Command::Package(parsed),
            None => return Ok(None),
        },
        "check" => Command::Check(checks::parse_args(rest)?),
        other => bail!("unknown command `{other}`\n\n{}", usage_text()),
    };

    Ok(Some(Cli { command }))
}

fn is_help_flag(arg: &str) -> bool {
    matches!(arg, "-h" | "--help" | "help")
}

fn take_target_value(args: &[String], index: &mut usize, current: &str) -> Result<String> {
    if let Some(value) = current.strip_prefix("--target=") {
        if value.is_empty() {
            bail!("--target requires a non-empty target triple");
        }
        return Ok(value.to_owned());
    }
    *index += 1;
    let Some(value) = args.get(*index) else {
        bail!("--target requires a target triple value");
    };
    if value.is_empty() || value.starts_with('-') {
        bail!("--target requires a valid target triple, got `{value}`");
    }
    Ok(value.clone())
}

fn parse_prepare_args(args: &[String]) -> Result<Option<PrepareArgs>> {
    let mut parsed = PrepareArgs::default();
    let mut index = 0;

    while let Some(arg) = args.get(index) {
        if is_help_flag(arg) {
            return Ok(None);
        }
        if arg == "--release" {
            parsed.release = true;
        } else if arg == "--force" || arg == "-f" {
            parsed.force = true;
        } else if arg == "--target" || arg.starts_with("--target=") {
            parsed.target = Some(take_target_value(args, &mut index, arg)?);
        } else {
            bail!("unknown argument for `prepare`: `{arg}`\n\n{}", usage_text());
        }
        index += 1;
    }

    Ok(Some(parsed))
}

fn parse_package_args(args: &[String]) -> Result<Option<PackageArgs>> {
    let mut parsed = PackageArgs::default();
    let mut index = 0;

    while let Some(arg) = args.get(index) {
        if is_help_flag(arg) {
            return Ok(None);
        }
        if arg == "--installer" {
            parsed.installer = true;
        } else if arg == "--target" || arg.starts_with("--target=") {
            parsed.target = Some(take_target_value(args, &mut index, arg)?);
        } else {
            bail!("unknown argument for `package`: `{arg}`\n\n{}", usage_text());
        }
        index += 1;
    }

    Ok(Some(parsed))
}

#[cfg(test)]
mod tests {
    use super::{Cli, Command, PackageArgs, PrepareArgs, parse_args};

    fn to_strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_owned()).collect()
    }

    #[test]
    fn parses_prepare_with_all_flags() -> anyhow::Result<()> {
        let cli = parse_args(&to_strings(&[
            "prepare",
            "--release",
            "--target",
            "aarch64-apple-darwin",
            "--force",
        ]))?;
        assert_eq!(
            cli,
            Some(Cli {
                command: Command::Prepare(PrepareArgs {
                    release: true,
                    target: Some("aarch64-apple-darwin".to_owned()),
                    force: true,
                }),
            })
        );
        Ok(())
    }

    #[test]
    fn parses_package_with_equals_target() -> anyhow::Result<()> {
        let cli = parse_args(&to_strings(&["package", "--target=x86_64-unknown-linux-gnu"]))?;
        assert_eq!(
            cli,
            Some(Cli {
                command: Command::Package(PackageArgs {
                    installer: false,
                    target: Some("x86_64-unknown-linux-gnu".to_owned()),
                }),
            })
        );
        Ok(())
    }

    #[test]
    fn rejects_unknown_argument() {
        assert!(parse_args(&to_strings(&["package", "--release"])).is_err());
        assert!(parse_args(&to_strings(&["prepare", "--target"])).is_err());
    }
}
