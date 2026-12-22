//! Distribution formats that require the host's platform packaging tools.
use crate::{
    BuildProfile, DesktopManifest, ProductMetadata, TargetArch, TargetOs, TargetSpec, WorkspaceLayout,
    download::{replace_file, sha256_file, write_file_atomic},
    package::{copy_with_mode, is_executable_resource, render_linux_desktop_entry},
};
use anyhow::{Context as _, Result, ensure};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

pub(crate) fn build(
    layout: &WorkspaceLayout,
    target: &TargetSpec,
    manifest: &DesktopManifest,
    portable: &Path,
    resources: &[(String, PathBuf)],
) -> Result<Vec<PathBuf>> {
    let dist = portable.parent().context("missing package directory")?;
    match target.os {
        TargetOs::Windows => windows(layout, target, manifest, dist),
        TargetOs::Macos => macos(target, manifest, dist, portable),
        TargetOs::Linux => linux(layout, target, manifest, dist, resources),
    }
}

fn run(command: &mut Command) -> Result<()> {
    let tool = command.get_program().to_string_lossy().into_owned();
    let status = command.status().with_context(|| format!("cannot launch {tool}"))?;
    ensure!(status.success(), "{tool} exited with {status}");
    Ok(())
}

fn windows(
    layout: &WorkspaceLayout,
    target: &TargetSpec,
    manifest: &DesktopManifest,
    dist: &Path,
) -> Result<Vec<PathBuf>> {
    let stage = layout.profile_dir(target, BuildProfile::Release);
    let hash = sha256_file(&stage.join("verge-mihomo.exe"))?;
    let arch = target.arch.label();
    let version = &manifest.version;
    let numeric = version.split(['-', '+']).next().context("missing version")?;
    ensure!(
        numeric.split('.').count() == 3 && numeric.split('.').all(|s| s.parse::<u16>().is_ok()),
        "invalid Windows version {numeric}"
    );
    let output = dist.join(format!("Clash.Phoenix_{version}_{arch}-setup.exe"));
    let staged = dist.join(format!(".setup-{}.exe", std::process::id()));
    let nsis = std::env::var_os("CVR_MAKENSIS").unwrap_or_else(|| "makensis".into());
    let mut command = Command::new(nsis);
    let prefix = if cfg!(windows) { "/" } else { "-" };
    for option in ["WX", "V3", "INPUTCHARSET", "UTF8"] {
        if option == "UTF8" {
            command.arg(option);
        } else {
            command.arg(format!("{prefix}{option}"));
        }
    }
    command
        .arg(format!("{prefix}DARCH={arch}"))
        .arg(format!("{prefix}DVERSION={version}"))
        .arg(format!("{prefix}DNUMERIC_VERSION={numeric}.0"))
        .arg(format!("{prefix}DOUTPUT={}", staged.display()))
        .arg(format!("{prefix}DASSETS={}", layout.desktop_dir.display()))
        .arg(format!("{prefix}DSTAGE={}", stage.display()))
        .arg(format!("{prefix}DMIHOMO_SHA256={hash}"))
        .arg(layout.desktop_dir.join("packages/windows/installer.nsi"));
    run(&mut command)?;
    replace_file(&staged, &output)?;
    Ok(vec![output])
}

struct Staging(PathBuf);

impl Staging {
    fn create(parent: &Path) -> Result<Self> {
        let path = parent.join(format!(".installer-{}", std::process::id()));
        fs::create_dir(&path).with_context(|| format!("cannot create {}", path.display()))?;
        Ok(Self(path))
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn macos(target: &TargetSpec, manifest: &DesktopManifest, dist: &Path, app: &Path) -> Result<Vec<PathBuf>> {
    ensure!(cfg!(target_os = "macos"), "creating a disk image requires macOS");
    let stage = Staging::create(dist)?;
    let arch = if target.arch == TargetArch::Arm64 {
        "aarch64"
    } else {
        "x64"
    };
    let version = &manifest.version;
    let name = app.file_name().context("application name is missing")?;
    let dmg = dist.join(format!("Clash.Phoenix_{version}_{arch}.dmg"));
    let archive = dist.join(format!("Clash.Phoenix_{version}_{arch}.app.tar.gz"));
    run(Command::new("ditto").arg(app).arg(stage.0.join(name)))?;
    run(Command::new("ln")
        .args(["-s", "/Applications"])
        .arg(stage.0.join("Applications")))?;
    run(Command::new("hdiutil")
        .args([
            "create",
            "-ov",
            "-format",
            "UDZO",
            "-volname",
            "Clash Phoenix",
            "-srcfolder",
        ])
        .arg(&stage.0)
        .arg(&dmg))?;
    run(Command::new("tar")
        .current_dir(dist)
        .arg("-czf")
        .arg(&archive)
        .arg(name))?;
    Ok(vec![dmg, archive])
}

fn linux(
    layout: &WorkspaceLayout,
    target: &TargetSpec,
    manifest: &DesktopManifest,
    dist: &Path,
    resources: &[(String, PathBuf)],
) -> Result<Vec<PathBuf>> {
    ensure!(
        cfg!(target_os = "linux"),
        "Linux installers require dpkg-deb and rpmbuild on Linux"
    );
    let work = Staging::create(dist)?;
    let root = work.0.join("root");
    let release = layout.profile_dir(target, BuildProfile::Release);
    let product = ProductMetadata::DEFAULT;
    // The helpers retain their protocol-defined names. Keep them out of
    // /usr/bin so both Phoenix and the original client can be installed.
    let private = root.join("usr/lib/clash-phoenix");
    for name in [product.binary_name, product.core_binary_name]
        .into_iter()
        .chain(product.service_binaries.iter().copied())
    {
        copy_with_mode(&release.join(name), &private.join(name), true)?;
    }
    #[cfg(target_os = "linux")]
    {
        let bin = root.join("usr/bin");
        fs::create_dir_all(&bin)?;
        std::os::unix::fs::symlink("../lib/clash-phoenix/clash-phoenix", bin.join(product.binary_name))?;
    }
    for (name, src) in resources {
        copy_with_mode(
            src,
            &root.join("usr/lib/clash-phoenix/resources").join(name),
            is_executable_resource(name),
        )?;
    }
    for (size, file) in [(32, "32x32.png"), (128, "128x128.png"), (256, "128x128@2x.png")] {
        copy_with_mode(
            &layout.desktop_dir.join("icons").join(file),
            &root.join(format!("usr/share/icons/hicolor/{size}x{size}/apps/clash-phoenix.png")),
            false,
        )?;
    }
    let desktop = render_linux_desktop_entry(layout, manifest);
    write_file_atomic(
        &root.join("usr/share/applications/clash-phoenix.desktop"),
        desktop.as_bytes(),
        false,
    )?;
    let (deb_arch, rpm_arch) = match target.arch {
        TargetArch::X64 => ("amd64", "x86_64"),
        TargetArch::Ia32 => ("i386", "i686"),
        TargetArch::Arm64 => ("arm64", "aarch64"),
        TargetArch::Arm => ("armhf", "armv7hl"),
        TargetArch::Riscv64 => ("riscv64", "riscv64"),
        TargetArch::Loong64 => ("loong64", "loongarch64"),
    };
    let version = &manifest.version;
    let scripts = layout.desktop_dir.join("packages/linux");
    let deb = dist.join(format!("Clash.Phoenix_{version}_{deb_arch}.deb"));
    let rpm = dist.join(format!("Clash.Phoenix-{version}-1.{rpm_arch}.rpm"));
    let control = format!(
        "Package: clash-phoenix\nVersion: {version}\nArchitecture: {deb_arch}\n\
        Maintainer: Clash Phoenix contributors <noreply@github.com>\nSection: net\nPriority: optional\n\
        Depends: libayatana-appindicator3-1, libgtk-3-0, libvulkan1, libxkbcommon0, libxkbcommon-x11-0, libwayland-client0, libxcb1, xdg-utils, openssl\n\
        Description: Native GPUI desktop interface for Mihomo\n"
    );
    write_file_atomic(&root.join("DEBIAN/control"), control.as_bytes(), false)?;
    copy_with_mode(&scripts.join("post-install.sh"), &root.join("DEBIAN/postinst"), true)?;
    copy_with_mode(&scripts.join("pre-remove.sh"), &root.join("DEBIAN/prerm"), true)?;
    run(Command::new("dpkg-deb")
        .args(["--root-owner-group", "--build"])
        .arg(&root)
        .arg(&deb))?;

    let rpm_version = version.replace('-', "_");
    let preun = fs::read_to_string(scripts.join("pre-remove.sh"))?;
    let post = fs::read_to_string(scripts.join("post-install-rpm.sh"))?;
    let template = format!(
        r#"Name: clash-phoenix
Version: {rpm_version}
Release: 1
Summary: Native GPUI desktop interface for Mihomo
License: GPL-3.0-only
Requires: libayatana-appindicator-gtk3, gtk3, vulkan-loader, xdg-utils, openssl
Recommends: policycoreutils, policycoreutils-python-utils
%global debug_package %{{nil}}
%global __os_install_post %{{nil}}
%description
Clash Phoenix desktop client
%install
mkdir -p "%{{buildroot}}"
cp -a "%{{_topdir}}/root/usr" "%{{buildroot}}/"
%post -p /bin/bash
{post}
%preun -p /bin/bash
{preun}
%files
/usr/bin/clash-phoenix
/usr/lib/clash-phoenix
/usr/share/applications/clash-phoenix.desktop
/usr/share/icons/hicolor/*/apps/clash-phoenix.png
"#
    );
    let spec = work.0.join("clash-phoenix.spec");
    fs::write(&spec, template)?;
    run(Command::new("rpmbuild")
        .arg("-bb")
        .arg("--define")
        .arg(format!("_topdir {}", work.0.display()))
        .arg("--target")
        .arg(rpm_arch)
        .arg(&spec))?;
    let built = work
        .0
        .join(format!("RPMS/{rpm_arch}/clash-phoenix-{rpm_version}-1.{rpm_arch}.rpm"));
    replace_file(&built, &rpm)?;
    Ok(vec![deb, rpm])
}
