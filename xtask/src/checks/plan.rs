use std::collections::BTreeSet;

use anyhow::{Context as _, Result, bail};
use serde::{Deserialize, Serialize};

use super::repo::{Repo, require_success};

const LOGGING: &str = "phoenix-logging";
const XTASK: &str = "xtask";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Platform {
    Portable,
    Native,
    Linux,
}

/// A workspace member as declared by its manifest.
#[derive(Debug, Clone)]
pub(super) struct Member {
    pub(super) name: String,
    /// Slash-separated directory relative to the workspace root.
    dir: String,
    /// Declared dependency names, before renames and across every kind and target.
    dependencies: Vec<String>,
    platform: Option<String>,
}

impl Member {
    /// Whether this package is validated on its own rather than as part of the app.
    fn is_independent(&self) -> bool {
        self.dir.starts_with("crates/") || self.dir == XTASK
    }

    fn owns(&self, path: &str) -> bool {
        path.strip_prefix(self.dir.as_str())
            .is_some_and(|rest| rest.starts_with('/'))
    }

    fn platform(&self) -> Result<Platform> {
        match self.platform.as_deref() {
            Some("portable") => Ok(Platform::Portable),
            Some("native") => Ok(Platform::Native),
            Some("linux") => Ok(Platform::Linux),
            _ => bail!(
                "Set [package.metadata.cvr] platform = \"portable\", \"native\", or \"linux\" in {}/Cargo.toml ({})",
                self.dir,
                self.name
            ),
        }
    }
}

#[derive(Deserialize)]
struct Metadata {
    packages: Vec<MetadataPackage>,
    workspace_members: Vec<String>,
    workspace_root: String,
}

#[derive(Deserialize)]
struct MetadataPackage {
    id: String,
    name: String,
    manifest_path: String,
    dependencies: Vec<MetadataDependency>,
    metadata: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct MetadataDependency {
    name: String,
}

pub(super) fn workspace(repo: &Repo) -> Result<Vec<Member>> {
    let output = repo
        .tool("cargo")
        .args(["metadata", "--no-deps", "--format-version", "1", "--locked"])
        .stderr(std::process::Stdio::inherit())
        .output()
        .context("failed to start cargo metadata")?;
    require_success(output.status, "cargo metadata")?;
    parse_metadata(&output.stdout)
}

/// Name of the application package, which is identified by its directory.
pub(super) fn desktop_package(members: &[Member]) -> Result<&str> {
    members
        .iter()
        .find(|member| member.dir == "desktop")
        .map(|member| member.name.as_str())
        .context("no workspace member in desktop/")
}

fn parse_metadata(json: &[u8]) -> Result<Vec<Member>> {
    let metadata: Metadata = serde_json::from_slice(json).context("invalid cargo metadata output")?;
    let root = metadata.workspace_root.replace('\\', "/");
    metadata
        .packages
        .into_iter()
        .filter(|package| metadata.workspace_members.contains(&package.id))
        .map(|package| {
            let manifest = package.manifest_path.replace('\\', "/");
            let dir = manifest
                .strip_prefix(root.as_str())
                .and_then(|path| path.strip_prefix('/'))
                .and_then(|path| path.strip_suffix("/Cargo.toml"))
                .with_context(|| format!("unexpected manifest location: {manifest}"))?;
            Ok(Member {
                dir: dir.to_owned(),
                dependencies: package.dependencies.into_iter().map(|dep| dep.name).collect(),
                platform: package
                    .metadata
                    .as_ref()
                    .and_then(|metadata| metadata.pointer("/cvr/platform")?.as_str())
                    .map(str::to_owned),
                name: package.name,
            })
        })
        .collect()
}

/// Whether a path can change the outcome of Rust validation.
pub(super) fn is_rust_input(path: &str) -> bool {
    const ROOT_FILES: [&str; 10] = [
        "scripts/release/linux-deps.sh",
        "rust-toolchain",
        "rust-toolchain.toml",
        "rustfmt.toml",
        ".rustfmt.toml",
        "clippy.toml",
        ".clippy.toml",
        "deny.toml",
        "crates/AGENTS.md",
        "desktop/AGENTS.md",
    ];
    const WORKFLOWS: [&str; 7] = [
        "rust",
        "cargo",
        "crate",
        "desktop",
        "clippy",
        "cross_check",
        "backend-guardrails",
    ];

    let file = path.rsplit('/').next().unwrap_or(path);
    let is_workflow = path.strip_prefix(".github/workflows/").is_some_and(|name| {
        (name.ends_with(".yml") || name.ends_with(".yaml")) && WORKFLOWS.iter().any(|part| name.contains(part))
    });
    let in_package = ["crates/", "desktop/", "xtask/"]
        .iter()
        .any(|dir| path.starts_with(dir));
    (in_package && !path.ends_with(".md"))
        || matches!(file, "Cargo.toml" | "Cargo.lock")
        || path.ends_with(".rs")
        || [".cargo/", ".githooks/"].iter().any(|dir| path.starts_with(dir))
        || ROOT_FILES.contains(&path)
        || is_workflow
}

/// Whether a path defines how validation itself is selected or run.
fn is_validation_rule(path: &str) -> bool {
    path == "xtask/src/checks.rs" || path.starts_with("xtask/src/checks/")
}

/// Enforces dependency direction between workspace members.
pub(super) fn check_boundaries(members: &[Member]) -> Result<()> {
    let names: BTreeSet<&str> = members.iter().map(|member| member.name.as_str()).collect();
    for member in members {
        let is_crate = member.dir.starts_with("crates/");
        for dep in &member.dependencies {
            let dep = dep.as_str();
            let allowed = if member.dir == XTASK {
                !names.contains(dep)
            } else if is_crate {
                !names.contains(dep) || (dep == LOGGING && member.name != LOGGING)
            } else {
                dep != XTASK
            };
            if !allowed {
                bail!("{} must not depend on workspace member {dep}", member.name);
            }
            if is_crate && (dep.starts_with("gpui") || dep.starts_with("tauri") || dep == "wry") {
                bail!("{} must stay independent of the UI framework {dep}", member.name);
            }
        }
    }
    for member in members.iter().filter(|member| member.is_independent()) {
        member.platform()?;
    }
    Ok(())
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct PlanOptions {
    pub(super) all: bool,
    pub(super) package: Option<String>,
    /// Also run portable packages on every operating system.
    pub(super) deep: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum FormatScope {
    Workspace,
    Desktop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum DesktopScope {
    None,
    Check,
    Validate,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct MatrixEntry {
    os: &'static str,
    packages: Vec<String>,
}

/// Deterministic validation plan shared by hooks, local runs and CI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Plan {
    pub(super) paths: Vec<String>,
    pub(super) full: bool,
    pub(super) crates: Vec<String>,
    pub(super) matrix: Vec<MatrixEntry>,
    pub(super) host: String,
    /// Selected packages that this host cannot run.
    pub(super) unavailable: Vec<String>,
    pub(super) format: Option<FormatScope>,
    pub(super) boundaries: bool,
    /// App validation required in CI.
    pub(super) desktop: DesktopScope,
    /// App validation required locally.
    pub(super) local_desktop: DesktopScope,
}

#[derive(Default)]
struct Selection<'a> {
    names: BTreeSet<&'a str>,
    full: bool,
    desktop: bool,
    consumer: bool,
    api_risk: bool,
}

fn select<'a>(packages: &[&'a Member], paths: &[String], options: &PlanOptions) -> Result<Selection<'a>> {
    let mut selection = Selection {
        full: options.all,
        ..Selection::default()
    };
    if let Some(name) = &options.package {
        let member = packages
            .iter()
            .find(|member| member.name == *name)
            .with_context(|| format!("Expected xtask or a workspace package under crates/, got: {name}"))?;
        selection.names.insert(&member.name);
    }
    for path in paths.iter().filter(|path| is_rust_input(path)) {
        if path.starts_with("desktop/") && path != "desktop/AGENTS.md" {
            selection.desktop = true;
            continue;
        }
        if path.starts_with(".githooks/") {
            selection.names.insert(XTASK);
            continue;
        }
        let member = packages.iter().find(|member| member.owns(path));
        let Some(member) = member.filter(|_| !is_validation_rule(path)) else {
            selection.full = true;
            break;
        };
        selection.names.insert(&member.name);
        if member.dir == XTASK {
            continue;
        }
        let file = &path[member.dir.len() + 1..];
        if is_test_file(file) {
            continue;
        }
        selection.consumer = true;
        // Even a leaf module can be re-exported or implement a public type.
        selection.api_risk |= !is_locale_file(file);
        if member.name == LOGGING {
            let dependents = packages
                .iter()
                .filter(|other| other.dependencies.iter().any(|dep| dep == LOGGING));
            selection.names.extend(dependents.map(|other| other.name.as_str()));
        }
    }
    Ok(selection)
}

fn is_test_file(file: &str) -> bool {
    ["tests/", "bench/", "benches/", "src/tests/"]
        .iter()
        .any(|dir| file.starts_with(dir))
        || file == "src/tests.rs"
}

fn is_locale_file(file: &str) -> bool {
    file.strip_prefix("locales/")
        .is_some_and(|name| !name.contains('/') && (name.ends_with(".yml") || name.ends_with(".yaml")))
}

pub(super) fn plan(members: &[Member], paths: Vec<String>, options: &PlanOptions, host: &str) -> Result<Plan> {
    let mut packages: Vec<&Member> = members.iter().filter(|member| member.is_independent()).collect();
    packages.sort_by(|a, b| a.name.cmp(&b.name));
    let selection = select(&packages, &paths, options)?;

    let mut crates = Vec::new();
    let mut unavailable = Vec::new();
    // Hosted macOS runners often have no capacity, so they must not gate pull requests.
    let systems: &[_] = if options.deep {
        &["ubuntu-22.04", "windows-latest", "macos-15-intel"]
    } else {
        &["ubuntu-22.04", "windows-latest"]
    };
    let mut matrix: Vec<_> = systems
        .iter()
        .map(|os| MatrixEntry {
            os,
            packages: Vec::new(),
        })
        .collect();
    for member in packages {
        if !selection.full && !selection.names.contains(member.name.as_str()) {
            continue;
        }
        let platform = member.platform()?;
        let everywhere = platform == Platform::Native || (options.deep && platform == Platform::Portable);
        for entry in matrix.iter_mut().take(if everywhere { systems.len() } else { 1 }) {
            entry.packages.push(member.name.clone());
        }
        if platform == Platform::Linux && host != "linux" {
            unavailable.push(member.name.clone());
        }
        crates.push(member.name.clone());
    }

    let boundaries = selection.full || !crates.is_empty();
    let desktop = selection.full || selection.desktop;
    let scope = |consumer: bool| match (desktop, consumer) {
        (true, _) => DesktopScope::Validate,
        (false, true) => DesktopScope::Check,
        (false, false) => DesktopScope::None,
    };
    Ok(Plan {
        paths,
        full: selection.full,
        crates,
        matrix: matrix.into_iter().filter(|entry| !entry.packages.is_empty()).collect(),
        host: host.to_owned(),
        unavailable,
        format: match (boundaries, desktop) {
            (true, _) => Some(FormatScope::Workspace),
            (false, true) => Some(FormatScope::Desktop),
            (false, false) => None,
        },
        boundaries,
        desktop: scope(selection.consumer),
        local_desktop: scope(selection.api_risk),
    })
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    const DESKTOP: &str = "clash-phoenix";

    fn member(name: &str, dir: &str, platform: Option<&str>, dependencies: &[&str]) -> Member {
        Member {
            name: name.to_owned(),
            dir: dir.to_owned(),
            dependencies: dependencies.iter().map(|dep| (*dep).to_owned()).collect(),
            platform: platform.map(str::to_owned),
        }
    }

    pub(in crate::checks) fn fixture() -> Vec<Member> {
        vec![
            member(DESKTOP, "desktop", None, &[LOGGING, "leaf", "signal", "gpui"]),
            member(XTASK, "xtask", Some("native"), &["anyhow"]),
            member(LOGGING, "crates/phoenix-logging", Some("portable"), &["log"]),
            member("leaf", "crates/leaf", Some("portable"), &["serde"]),
            member("leaf-extra", "crates/leaf-extra", Some("native"), &[LOGGING]),
            member("signal", "crates/signal", Some("linux"), &[LOGGING]),
        ]
    }

    fn plan_for(paths: &[&str], host: &str) -> Result<Plan> {
        let paths = paths.iter().map(|path| (*path).to_owned()).collect();
        plan(&fixture(), paths, &PlanOptions::default(), host)
    }

    #[test]
    fn scopes_follow_the_changed_owner() -> Result<()> {
        use DesktopScope::{Check, None as Skip, Validate};
        let cases: [(&[&str], &[&str], DesktopScope, DesktopScope); 9] = [
            (&["README.md", "docs/a.md", "desktop/README.md"], &[], Skip, Skip),
            (&["desktop/locales/en/home.json"], &[], Validate, Validate),
            (&["crates/leaf/src/lib.rs"], &["leaf"], Check, Check),
            (&["crates/leaf/tests/api.rs"], &["leaf"], Skip, Skip),
            (&["crates/leaf/locales/en.yml"], &["leaf"], Check, Skip),
            (&["xtask/src/package.rs"], &["xtask"], Skip, Skip),
            (&[".githooks/pre-push"], &["xtask"], Skip, Skip),
            (
                &["crates/phoenix-logging/src/lib.rs"],
                &["leaf-extra", LOGGING, "signal"],
                Check,
                Check,
            ),
            // A cross-scope move is a deletion plus an addition.
            (
                &["crates/leaf/src/a.rs", "desktop/src/a.rs"],
                &["leaf"],
                Validate,
                Validate,
            ),
        ];
        for (paths, crates, desktop, local) in cases {
            let plan = plan_for(paths, "linux")?;
            assert_eq!(plan.crates, crates, "{paths:?}");
            assert_eq!((plan.desktop, plan.local_desktop), (desktop, local), "{paths:?}");
            assert_eq!(plan.boundaries, !crates.is_empty(), "{paths:?}");
        }
        Ok(())
    }

    #[test]
    fn shared_inputs_select_everything() -> Result<()> {
        for path in [
            "Cargo.lock",
            ".cargo/config.toml",
            "xtask/src/checks/plan.rs",
            "crates/removed/src/lib.rs",
            ".github/workflows/lint-clippy.yml",
            "crates/AGENTS.md",
            "desktop/AGENTS.md",
        ] {
            let plan = plan_for(&[path], "linux")?;
            assert!(plan.full && plan.crates.len() == 5, "{path}");
            assert_eq!(plan.desktop, DesktopScope::Validate, "{path}");
        }
        Ok(())
    }

    #[test]
    fn linux_only_packages_stay_on_linux() -> Result<()> {
        let options = PlanOptions {
            all: true,
            deep: true,
            ..PlanOptions::default()
        };
        let plan_on = |host| plan(&fixture(), Vec::new(), &options, host);
        assert_eq!(plan_on("windows")?.unavailable, ["signal"]);
        assert!(plan_on("linux")?.unavailable.is_empty());
        let on: Vec<_> = plan_on("windows")?
            .matrix
            .iter()
            .filter(|entry| entry.packages.iter().any(|name| name == "signal"))
            .map(|entry| entry.os)
            .collect();
        assert_eq!(on, ["ubuntu-22.04"]);
        Ok(())
    }

    #[test]
    fn matrix_expands_native_packages_and_deep_portable_ones() -> Result<()> {
        let matrix = |plan: Plan| -> Vec<_> {
            let entries = plan.matrix.into_iter();
            entries.map(|entry| (entry.os, entry.packages.join(" "))).collect()
        };
        let paths = ["crates/leaf/src/lib.rs", "crates/leaf-extra/src/lib.rs"];
        assert_eq!(
            matrix(plan_for(&paths, "linux")?),
            [
                ("ubuntu-22.04", "leaf leaf-extra".to_owned()),
                ("windows-latest", "leaf-extra".to_owned()),
            ]
        );
        let deep = PlanOptions {
            deep: true,
            ..PlanOptions::default()
        };
        let paths = paths.map(str::to_owned).to_vec();
        assert_eq!(
            matrix(plan(&fixture(), paths, &deep, "linux")?),
            ["ubuntu-22.04", "windows-latest", "macos-15-intel"].map(|os| (os, "leaf leaf-extra".to_owned()))
        );
        Ok(())
    }

    #[test]
    fn boundaries_reject_member_and_framework_dependencies() {
        assert!(check_boundaries(&fixture()).is_ok());
        for (name, dir, dependency) in [
            ("bad", "crates/bad", "leaf"),
            ("bad", "crates/bad", DESKTOP),
            ("bad", "crates/bad", "gpui"),
            ("bad", "crates/bad", "tauri"),
            (LOGGING, "crates/other", LOGGING),
            (XTASK, "xtask", LOGGING),
            ("app", "app", XTASK),
        ] {
            let mut members = fixture();
            members.push(member(name, dir, Some("portable"), &[dependency]));
            assert!(check_boundaries(&members).is_err(), "{name} -> {dependency}");
        }
        let mut members = fixture();
        members.push(member("bad", "crates/bad", None, &[]));
        assert!(check_boundaries(&members).is_err());
    }

    #[test]
    fn metadata_directories_are_workspace_relative() -> Result<()> {
        let json = br#"{"workspace_root":"C:\\w","workspace_members":["a"],"packages":[
            {"id":"a","name":"leaf","manifest_path":"C:\\w\\crates\\leaf\\Cargo.toml",
             "dependencies":[{"name":"real","rename":"alias"}],"metadata":{"cvr":{"platform":"linux"}}},
            {"id":"b","name":"outside","manifest_path":"D:\\x\\Cargo.toml","dependencies":[],"metadata":null}]}"#;
        let members = parse_metadata(json)?;
        assert_eq!(members.len(), 1);
        assert_eq!(members[0].dir, "crates/leaf");
        assert_eq!(members[0].dependencies, ["real"]);
        assert_eq!(members[0].platform()?, Platform::Linux);
        Ok(())
    }
}
