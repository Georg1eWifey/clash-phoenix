# Contributing to Clash Phoenix

Clash Phoenix is a native Rust workspace. [AGENTS.md](AGENTS.md) maps each area
to its integration rules. [REVIEW.md](REVIEW.md) explains the review process.

## Contribution Expectations

Contributors own the result. Explain what a user observes, what causes the
problem, why your change helps, and how you verified it.

- Link a pre-existing issue for product fixes and features. Ask maintainers
  to open or approve one if needed. Self-scoped maintenance needs no issue.
  Use approved private tracking for sensitive problems.
- Keep changes within the agreed scope. Preserve local configuration, existing
  defaults, user-selected ports and independent transactions.
- Do not pad a change with speculative code or checks. Add a focused test
  for a real regression, an explicit requirement or a subtle contract.
- Use the [pull request template](.github/PULL_REQUEST_TEMPLATE.md). Document
  untested platforms and any remaining risks. Include comparable before and
  after measurements when claiming a performance improvement.
- AI assistance is welcome. When an agent produces or co-produces a PR, end
  its description with `Assisted by: <model> <effort>`. Omit unavailable effort.
  [Automated review](.github/workflows/pr-ai-slop-review.md) may flag changes
  with `ai-slop:med` or `ai-slop:high`. Address the underlying evidence and
  scope in review. After changing agentic workflow sources or shared imports,
  run `gh aw compile` and include the generated lock files. Never hand-edit them.

## Development Setup

Install rustup, Git and a native development toolchain. The first Cargo invocation
in the repository uses [rust-toolchain.toml](rust-toolchain.toml) to select Rust,
rustfmt and Clippy. The desktop application has no JavaScript package installation
step. A few repository administration and release helpers under `scripts` use Node.js.

- **Windows** requires MSVC C++ build tools, a Windows SDK and a Direct3D 11 driver.
  Windows ARM64 builds may also need LLVM. For installers install NSIS 3 or set
  `CVR_MAKENSIS` to its executable.
- **Linux** needs C and C++ compilers, CMake, pkg-config, GTK 3, Ayatana AppIndicator,
  Fontconfig, FreeType, Wayland, XKB, X11, XCB and Vulkan development packages.
  [The CI package list](scripts/release/linux-deps.sh) gives Ubuntu names. The ARM
  branch of that script rewrites disposable runner package sources. Use the list
  as a reference on a personal machine.
- **macOS** requires Xcode with the command-line tools and Metal tooling. Signing
  and notarizing a distribution requires a developer identity.

### Development Workflow

```sh
cargo xtask prepare
cargo build --locked -p clash-phoenix
cargo run --locked -p clash-phoenix
```

`prepare` stages the compatible core, service helpers and resources in the target
directory. Repeat with `--release` before a release build. Pass the same explicit
`--target TRIPLE` to preparation, build and packaging when targeting another platform.
Omit `--target` consistently for the host's normal output folder.

The debug data directory uses the `.dev` suffix. A normal launch can start Mihomo,
request service permissions and change network settings. Close other proxy managers
first. Use the [isolated measurement entry](scripts/perf/GUIDE.md) for UI work
without a daily profile. Keep real subscription links and credentials private.

`desktop/src/ui` contains GPUI views and view state. `desktop/src/desktop.rs` owns
the event loop and windows. `desktop/src/core` and `desktop/src/feat` coordinate
the service, sidecar and configuration. Reusable policies live under `crates`.
See [localization](docs/CONTRIBUTING_i18n.md) for JSON and YAML catalogs.

### Choosing Validation

Run `cargo xtask check --help` for scope selection. The validator accepts local
changes, a package name, a base/head pair or the entire workspace.

| Scope | Command |
| --- | --- |
| Show the plan | `cargo xtask check scope` |
| Run relevant checks | `cargo xtask check validate` |
| Desktop | `cargo xtask check desktop` |
| One reusable crate | `cargo xtask check crate phoenix-mihomo` |
| Ownership and source rules | `cargo xtask check boundaries` and `cargo xtask check guardrails` |
| UI translations | `cargo xtask check locales` |
| Release notes | `cargo xtask check changelog` |
| Format | `cargo fmt --all --check` |
| Full tests | `cargo test --workspace --locked` |
| Lint | `cargo clippy --workspace --locked --all-targets -- -D warnings` |
| Cross-target verification | `cargo xtask check cross --target TRIPLE` |

Pull requests and CI lint the macOS code from a Linux runner. `MACOS_RUNNER` is
reserved for macOS packaging builds rather than lint/test runs.

Changes to the UI test entry also need a build with `--features ui-test`.
For changes to the frame sampler, check `--features frame-metrics`. Test compact
and regular window sizes, keyboard-only use, dark and light contrast, repeated
navigation and operation with the core offline.

### Packaging

```sh
cargo xtask prepare --release
cargo build --locked --release -p clash-phoenix
cargo xtask package --installer
```

Omit `--installer` for an archive or macOS app bundle only. Outputs go to
`target/release/dist`. Test builds are rejected by the packager. Local
builds use manual updates. A distribution with a reachable signed feed
can set `CVR_UPDATE_ENDPOINT` and `CVR_UPDATE_PUBKEY` at compile time.
Keep private signing material outside the checkout.

### Releasing

Pushing a version tag builds and publishes every installer:

1. Set the version with `bash scripts/release/version.sh set 2.6.2` and give
   `Changelog.md` a matching `## v2.6.2` heading. Commit and push to `main`.
2. Run `git tag v2.6.2` and `git push <remote> v2.6.2`.

The [Release Build](.github/workflows/release.yml) workflow packages Windows,
macOS and Linux, then publishes the release once every target has succeeded.
Until then it stays a draft. Tags such as `v2.6.2-rc` publish a pre-release.

Windows and Linux builds run on standard GitHub-hosted runners. macOS builds run
on the runner named by the `MACOS_RUNNER` repository variable (for example,
`blacksmith-6vcpu-macos-latest`), combining `x86_64` and `aarch64` in one job.
**Auto Build** builds Apple Silicon only with Blacksmith flex scheduling and LTO
disabled to conserve macOS runner minutes.

If the macOS runner is unavailable during a release, publish Windows and Linux first:
cancel the Release Build run if it still waits for one, then run **Publish
Without macOS** from the Actions tab with the tag. Then re-run the
failed jobs of the Release Build run within three days, while its packages are
kept. That adds the macOS packages and completes the update feed.

Stable releases also sign each package and update the feed that installed apps
poll. This uses the `UPDATER_PRIVATE_KEY` secret and the `CVR_UPDATE_PUBKEY` and
`CVR_UPDATE_ENDPOINT` variables. Keep a backup of the private key: installed apps
only accept updates signed with it. They cannot reach the feed while the
repository is private.

To build without publishing, run **Development Test** from the Actions tab and
choose platforms. Its packages are workflow artifacts that expire after three
days. **Auto Build** replaces the rolling `autobuild` pre-release. In a private
repository, macOS runners use ten times the Actions minutes of Linux runners.

### Before Committing

Use English code, comments, commit messages and PR text. Sign commits with
`git commit -S` and use a Conventional Commit subject. To use the project hooks
locally, run `cargo xtask check install-hooks`. The hooks validate the staged
content and pushed revisions without editing the index.
