use crate::{
    archive::{ArchiveEntry, write_deterministic_tar_gz, write_deterministic_zip},
    cli::PackageArgs,
    config::{BuildProfile, DesktopManifest, ProductMetadata, WorkspaceLayout},
    download::{replace_file, set_unix_permissions, write_file_atomic},
    target::{TargetOs, TargetSpec},
};
use anyhow::{Context as _, Result, bail};
use std::{
    fs,
    path::{Path, PathBuf},
};

const LINUX_ICON_FILES: &[&str] = &["32x32.png", "128x128.png", "128x128@2x.png", "icon.png"];

/// Result returned by [`package`].
#[derive(Debug, Clone)]
pub struct PackageOutput {
    pub target: TargetSpec,
    pub version: String,
    pub artifact_path: PathBuf,
    pub installers: Vec<PathBuf>,
}

/// Packages already-built release binaries and prepared resources for `target`.
///
/// Outputs under `target/[<triple>/]release/dist/`:
/// - Windows: portable `.zip`
/// - Linux: portable `.tar.gz`
/// - macOS: `Clash Phoenix.app` bundle (`Contents/MacOS`, `Contents/Resources`, `Info.plist`)
pub fn package(layout: &WorkspaceLayout, args: &PackageArgs) -> Result<PackageOutput> {
    let target = TargetSpec::resolve(args.target.as_deref())?;
    let manifest = DesktopManifest::load(layout)?;
    let release_dir = layout.profile_dir(&target, BuildProfile::Release);
    let resources_dir = layout.resources_dir(&target, BuildProfile::Release);
    let service_dir = layout.service_dir(&target, BuildProfile::Release);

    let main_exe = verify_release_inputs(&release_dir, &resources_dir, &service_dir, &manifest, &target)?;
    let core_exe = release_dir.join(target.binary_name(ProductMetadata::DEFAULT.core_binary_name));
    let mut resource_files = collect_sorted_files(&resources_dir)?;
    resource_files.retain(|(name, _)| {
        ProductMetadata::DEFAULT.required_geo_resources.contains(&name.as_str())
            || (target.os == TargetOs::Windows && name == "enableLoopback.exe")
            || (target.os == TargetOs::Macos && matches!(name.as_str(), "set_dns.sh" | "unset_dns.sh"))
            || (target.os.service_in_resources()
                && ProductMetadata::DEFAULT
                    .service_binaries
                    .iter()
                    .any(|stem| target.binary_name(stem) == *name))
    });
    for (name, path) in [
        ("licenses/Clash-Phoenix.txt", layout.workspace_root.join("LICENSE")),
        (
            "licenses/Maple-Mono.txt",
            layout.desktop_dir.join("assets/fonts/MapleMono-LICENSE.txt"),
        ),
        (
            "licenses/Material-Icons.txt",
            layout.desktop_dir.join("assets/material/LICENSE"),
        ),
    ] {
        resource_files.push((name.into(), path));
    }

    let dist_dir = release_dir.join("dist");
    fs::create_dir_all(&dist_dir).with_context(|| format!("failed to create {}", dist_dir.display()))?;

    let artifact_path = match target.os {
        TargetOs::Windows => package_windows_zip(&dist_dir, &manifest, &target, &main_exe, &core_exe, &resource_files)?,
        TargetOs::Linux => package_linux_tar_gz(
            layout,
            &dist_dir,
            &manifest,
            &target,
            &main_exe,
            &core_exe,
            &service_dir,
            &resource_files,
        )?,
        TargetOs::Macos => package_macos_app(layout, &dist_dir, &manifest, &main_exe, &core_exe, &resource_files)?,
    };

    let installers = if args.installer {
        crate::installer::build(layout, &target, &manifest, &artifact_path, &resource_files)?
    } else {
        Vec::new()
    };

    Ok(PackageOutput {
        installers,
        target,
        version: manifest.version,
        artifact_path,
    })
}

fn verify_release_inputs(
    release_dir: &Path,
    resources_dir: &Path,
    service_dir: &Path,
    manifest: &DesktopManifest,
    target: &TargetSpec,
) -> Result<PathBuf> {
    let main_exe = release_dir.join(target.binary_name(&manifest.package_name));
    if !main_exe.is_file() {
        bail!(
            "release binary not found at {}; build the desktop app in release mode first",
            main_exe.display()
        );
    }

    let core_exe = release_dir.join(target.binary_name(ProductMetadata::DEFAULT.core_binary_name));
    if !core_exe.is_file() {
        bail!(
            "Mihomo core binary not found at {}; run `cargo run -p xtask -- prepare --release` first",
            core_exe.display()
        );
    }

    for stem in ProductMetadata::DEFAULT.service_binaries {
        let bin = service_dir.join(target.binary_name(stem));
        if !bin.is_file() {
            bail!(
                "service binary not found at {}; run `cargo run -p xtask -- prepare --release` first",
                bin.display()
            );
        }
    }

    for geo in ProductMetadata::DEFAULT.required_geo_resources {
        let file = resources_dir.join(geo);
        if !file.is_file() {
            bail!(
                "required resource not found at {}; run `cargo run -p xtask -- prepare --release` first",
                file.display()
            );
        }
    }

    if target.os == TargetOs::Windows {
        let loopback = resources_dir.join("enableLoopback.exe");
        if !loopback.is_file() {
            bail!(
                "required Windows resource not found at {}; run `cargo run -p xtask -- prepare --release` first",
                loopback.display()
            );
        }
    }

    if target.os == TargetOs::Macos {
        for script in ["set_dns.sh", "unset_dns.sh"] {
            let path = resources_dir.join(script);
            if !path.is_file() {
                bail!(
                    "required macOS helper script not found at {}; run `cargo run -p xtask -- prepare --release` first",
                    path.display()
                );
            }
        }
    }

    let executable = fs::read(&main_exe)?;
    let marker = b"CVR_UI_TEST_HOME";
    if executable.windows(marker.len()).any(|part| part == marker) {
        bail!("refusing to distribute a UI test build, rebuild clash-phoenix --release without ui-test");
    }
    Ok(main_exe)
}

fn package_windows_zip(
    dist_dir: &Path,
    manifest: &DesktopManifest,
    target: &TargetSpec,
    main_exe: &Path,
    core_exe: &Path,
    resource_files: &[(String, PathBuf)],
) -> Result<PathBuf> {
    let zip_name = format!(
        "Clash.Phoenix_{}_{}_portable.zip",
        manifest.version,
        target.arch.label()
    );
    let final_path = dist_dir.join(&zip_name);
    let temp_path = dist_dir.join(format!(".{zip_name}.{}.tmp", std::process::id()));

    let mut entries = vec![
        ArchiveEntry::from_file(target.binary_name(&manifest.package_name), main_exe.to_path_buf(), true),
        ArchiveEntry::from_file(
            target.binary_name(ProductMetadata::DEFAULT.core_binary_name),
            core_exe.to_path_buf(),
            true,
        ),
    ];

    for (rel_path, abs_path) in resource_files {
        entries.push(ArchiveEntry::from_file(
            format!("resources/{rel_path}"),
            abs_path.clone(),
            is_executable_resource(rel_path),
        ));
    }

    if let Err(error) = write_deterministic_zip(&temp_path, &entries) {
        let _ = fs::remove_file(&temp_path);
        return Err(error);
    }
    if let Err(error) = replace_file(&temp_path, &final_path) {
        let _ = fs::remove_file(&temp_path);
        return Err(error);
    }

    Ok(final_path)
}

#[allow(
    clippy::too_many_arguments,
    reason = "internal platform packager keeps package() orchestration flat and clear"
)]
fn package_linux_tar_gz(
    layout: &WorkspaceLayout,
    dist_dir: &Path,
    manifest: &DesktopManifest,
    target: &TargetSpec,
    main_exe: &Path,
    core_exe: &Path,
    service_dir: &Path,
    resource_files: &[(String, PathBuf)],
) -> Result<PathBuf> {
    let archive_name = format!("Clash.Phoenix_{}_{}.tar.gz", manifest.version, target.arch.label());
    let root_dir = format!("clash-phoenix-{}-{}", manifest.version, target.arch.label());
    let final_path = dist_dir.join(&archive_name);
    let temp_path = dist_dir.join(format!(".{archive_name}.{}.tmp", std::process::id()));

    let mut entries = vec![
        ArchiveEntry::from_file(
            format!("{root_dir}/{}", target.binary_name(&manifest.package_name)),
            main_exe.to_path_buf(),
            true,
        ),
        ArchiveEntry::from_file(
            format!(
                "{root_dir}/{}",
                target.binary_name(ProductMetadata::DEFAULT.core_binary_name)
            ),
            core_exe.to_path_buf(),
            true,
        ),
    ];

    for stem in ProductMetadata::DEFAULT.service_binaries {
        let bin_name = target.binary_name(stem);
        entries.push(ArchiveEntry::from_file(
            format!("{root_dir}/{bin_name}"),
            service_dir.join(&bin_name),
            true,
        ));
    }

    for (rel_path, abs_path) in resource_files {
        entries.push(ArchiveEntry::from_file(
            format!("{root_dir}/resources/{rel_path}"),
            abs_path.clone(),
            is_executable_resource(rel_path),
        ));
    }

    let desktop_entry = render_linux_desktop_entry(layout, manifest);
    entries.push(ArchiveEntry::from_bytes(
        format!("{root_dir}/clash-phoenix.desktop"),
        desktop_entry.into_bytes(),
        false,
    ));

    let icons_dir = layout.desktop_dir.join("icons");
    for icon_name in LINUX_ICON_FILES {
        let icon_path = icons_dir.join(icon_name);
        if icon_path.is_file() {
            entries.push(ArchiveEntry::from_file(
                format!("{root_dir}/icons/{icon_name}"),
                icon_path,
                false,
            ));
        }
    }

    if let Err(error) = write_deterministic_tar_gz(&temp_path, &entries) {
        let _ = fs::remove_file(&temp_path);
        return Err(error);
    }
    if let Err(error) = replace_file(&temp_path, &final_path) {
        let _ = fs::remove_file(&temp_path);
        return Err(error);
    }

    Ok(final_path)
}

fn package_macos_app(
    layout: &WorkspaceLayout,
    dist_dir: &Path,
    manifest: &DesktopManifest,
    main_exe: &Path,
    core_exe: &Path,
    resource_files: &[(String, PathBuf)],
) -> Result<PathBuf> {
    let app_name = format!("{}.app", ProductMetadata::DEFAULT.product_name);
    let final_bundle = dist_dir.join(&app_name);
    let staging_bundle = dist_dir.join(format!(".{app_name}.{}.staging", std::process::id()));

    if staging_bundle.exists() {
        fs::remove_dir_all(&staging_bundle)
            .with_context(|| format!("failed to clear stale staging dir {}", staging_bundle.display()))?;
    }

    let build_result = build_macos_bundle_tree(layout, &staging_bundle, manifest, main_exe, core_exe, resource_files);
    if let Err(error) = build_result {
        let _ = fs::remove_dir_all(&staging_bundle);
        return Err(error);
    }

    if final_bundle.exists() {
        fs::remove_dir_all(&final_bundle)
            .with_context(|| format!("failed to remove previous {}", final_bundle.display()))?;
    }
    fs::rename(&staging_bundle, &final_bundle).with_context(|| {
        format!(
            "failed to publish macOS bundle {} -> {}",
            staging_bundle.display(),
            final_bundle.display()
        )
    })?;

    Ok(final_bundle)
}

fn build_macos_bundle_tree(
    layout: &WorkspaceLayout,
    bundle_root: &Path,
    manifest: &DesktopManifest,
    main_exe: &Path,
    core_exe: &Path,
    resource_files: &[(String, PathBuf)],
) -> Result<()> {
    let contents_dir = bundle_root.join("Contents");
    let macos_dir = contents_dir.join("MacOS");
    let bundle_resources_dir = contents_dir.join("Resources");
    let nested_resources_dir = bundle_resources_dir.join("resources");

    fs::create_dir_all(&macos_dir)?;
    fs::create_dir_all(&nested_resources_dir)?;

    copy_with_mode(main_exe, &macos_dir.join(&manifest.package_name), true)?;
    copy_with_mode(
        core_exe,
        &macos_dir.join(ProductMetadata::DEFAULT.core_binary_name),
        true,
    )?;

    let icns_src = layout.desktop_dir.join("icons").join("icon.icns");
    if !icns_src.is_file() {
        bail!("macOS bundle icon not found at {}", icns_src.display());
    }
    copy_with_mode(&icns_src, &bundle_resources_dir.join("icon.icns"), false)?;

    for (rel_path, abs_path) in resource_files {
        let dest = nested_resources_dir.join(rel_path);
        copy_with_mode(abs_path, &dest, is_executable_resource(rel_path))?;
    }

    let merge_plist_path = layout
        .desktop_dir
        .join("packages")
        .join("macos")
        .join("info_merge.plist");
    let merge_plist_raw = fs::read_to_string(&merge_plist_path).ok();
    let info_plist = render_macos_info_plist(manifest, merge_plist_raw.as_deref());
    write_file_atomic(&contents_dir.join("Info.plist"), info_plist.as_bytes(), false)?;

    Ok(())
}

pub(crate) fn copy_with_mode(src: &Path, dest: &Path, executable: bool) -> Result<()> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).with_context(|| format!("failed to create directory {}", parent.display()))?;
    }
    fs::copy(src, dest).with_context(|| format!("failed to copy {} -> {}", src.display(), dest.display()))?;
    set_unix_permissions(dest, executable)
}

fn collect_sorted_files(root: &Path) -> Result<Vec<(String, PathBuf)>> {
    let mut files = Vec::new();
    collect_files_recursive(root, root, &mut files)?;
    files.sort_by(|left, right| left.0.cmp(&right.0));
    Ok(files)
}

fn collect_files_recursive(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) -> Result<()> {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .with_context(|| format!("failed to read directory {}", dir.display()))?
        .collect::<std::result::Result<Vec<_>, _>>()
        .with_context(|| format!("failed to iterate directory {}", dir.display()))?
        .into_iter()
        .map(|entry| entry.path())
        .collect();
    entries.sort();

    for path in entries {
        let meta = fs::symlink_metadata(&path).with_context(|| format!("failed to inspect {}", path.display()))?;
        if meta.file_type().is_symlink() {
            bail!("refusing to package symlink inside resources: {}", path.display());
        }
        if meta.is_dir() {
            collect_files_recursive(root, &path, out)?;
        } else if meta.is_file() {
            let rel = path
                .strip_prefix(root)
                .with_context(|| format!("failed to relativize {}", path.display()))?;
            let normalized = rel
                .components()
                .map(|component| component.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            out.push((normalized, path));
        }
    }
    Ok(())
}

pub(crate) fn is_executable_resource(rel_path: &str) -> bool {
    let file_name = rel_path.rsplit('/').next().unwrap_or(rel_path);
    file_name.ends_with(".sh")
        || file_name.ends_with(".exe")
        || ProductMetadata::DEFAULT.service_binaries.contains(&file_name)
}

pub(crate) fn render_linux_desktop_entry(layout: &WorkspaceLayout, manifest: &DesktopManifest) -> String {
    let template_path = layout
        .desktop_dir
        .join("packages")
        .join("linux")
        .join("clash-phoenix.desktop");
    let raw = fs::read_to_string(&template_path).unwrap_or_else(|_| {
        concat!(
            "[Desktop Entry]\n",
            "Categories={{{categories}}}\n",
            "Comment={{{comment}}}\n",
            "Exec={{{exec}}} %u\n",
            "StartupWMClass={{{exec}}}\n",
            "Icon={{{icon}}}\n",
            "Name={{{name}}}\n",
            "Terminal=false\n",
            "Type=Application\n",
            "MimeType=x-scheme-handler/clash;\n",
        )
        .to_owned()
    });

    let mime_line = ProductMetadata::DEFAULT
        .url_schemes
        .iter()
        .map(|scheme| format!("x-scheme-handler/{scheme};"))
        .collect::<String>();

    let rendered = raw
        .replace("{{{categories}}}", ProductMetadata::DEFAULT.linux_categories)
        .replace("{{{comment}}}", &manifest.description)
        .replace("{{{exec}}}", &manifest.package_name)
        .replace("{{{icon}}}", &manifest.package_name)
        .replace("{{{name}}}", ProductMetadata::DEFAULT.product_name);

    let mut lines: Vec<String> = rendered
        .lines()
        .map(|line| {
            if line.starts_with("MimeType=") {
                format!("MimeType={mime_line}")
            } else {
                line.to_owned()
            }
        })
        .collect();
    if !lines.iter().any(|line| line.starts_with("MimeType=")) {
        lines.push(format!("MimeType={mime_line}"));
    }
    let mut output = lines.join("\n");
    output.push('\n');
    output
}

/// Renders a complete macOS `Info.plist`, registering URL schemes and merging `info_merge.plist`.
pub(crate) fn render_macos_info_plist(manifest: &DesktopManifest, info_merge_plist: Option<&str>) -> String {
    let product = ProductMetadata::DEFAULT;
    let schemes_xml: String = product
        .url_schemes
        .iter()
        .map(|scheme| format!("          <string>{}</string>\n", xml_escape(scheme)))
        .collect();

    let extra_dict_entries = info_merge_plist.and_then(extract_plist_dict_inner).map_or_else(
        || {
            format!(
                "  <key>AssociatedBundleIdentifiers</key>\n  <array>\n    <string>{}</string>\n  </array>\n",
                xml_escape(product.macos_service_bundle_id)
            )
        },
        |inner| format!("{}\n", inner.trim_matches(['\r', '\n'])),
    );

    format!(
        concat!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
            "<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n",
            "<plist version=\"1.0\">\n",
            "<dict>\n",
            "  <key>CFBundleDevelopmentRegion</key>\n",
            "  <string>English</string>\n",
            "  <key>CFBundleDisplayName</key>\n",
            "  <string>{product_name}</string>\n",
            "  <key>CFBundleExecutable</key>\n",
            "  <string>{executable}</string>\n",
            "  <key>CFBundleIconFile</key>\n",
            "  <string>icon.icns</string>\n",
            "  <key>CFBundleIdentifier</key>\n",
            "  <string>{identifier}</string>\n",
            "  <key>CFBundleInfoDictionaryVersion</key>\n",
            "  <string>6.0</string>\n",
            "  <key>CFBundleName</key>\n",
            "  <string>{product_name}</string>\n",
            "  <key>CFBundlePackageType</key>\n",
            "  <string>APPL</string>\n",
            "  <key>CFBundleShortVersionString</key>\n",
            "  <string>{version}</string>\n",
            "  <key>CFBundleVersion</key>\n",
            "  <string>{version}</string>\n",
            "  <key>CSResourcesFileMapped</key>\n",
            "  <true/>\n",
            "  <key>LSApplicationCategoryType</key>\n",
            "  <string>{category}</string>\n",
            "  <key>LSMinimumSystemVersion</key>\n",
            "  <string>{min_os}</string>\n",
            "  <key>NSHighResolutionCapable</key>\n",
            "  <true/>\n",
            "  <key>NSHumanReadableCopyright</key>\n",
            "  <string>{copyright}</string>\n",
            "  <key>NSSupportsAutomaticGraphicsSwitching</key>\n",
            "  <true/>\n",
            "  <key>CFBundleURLTypes</key>\n",
            "  <array>\n",
            "    <dict>\n",
            "      <key>CFBundleTypeRole</key>\n",
            "      <string>Viewer</string>\n",
            "      <key>CFBundleURLName</key>\n",
            "      <string>{identifier}</string>\n",
            "      <key>CFBundleURLSchemes</key>\n",
            "      <array>\n",
            "{schemes_xml}",
            "      </array>\n",
            "    </dict>\n",
            "  </array>\n",
            "{extra_dict_entries}",
            "</dict>\n",
            "</plist>\n",
        ),
        product_name = xml_escape(product.product_name),
        executable = xml_escape(&manifest.package_name),
        identifier = xml_escape(&manifest.bundle_identifier),
        version = xml_escape(&manifest.version),
        category = xml_escape(product.macos_category),
        min_os = xml_escape(product.macos_min_system_version),
        copyright = xml_escape(product.copyright),
        schemes_xml = schemes_xml,
        extra_dict_entries = extra_dict_entries,
    )
}

fn extract_plist_dict_inner(plist: &str) -> Option<&str> {
    let start_tag = "<dict>";
    let end_tag = "</dict>";
    let start = plist.find(start_tag)? + start_tag.len();
    let end = plist.rfind(end_tag)?;
    if end <= start {
        return None;
    }
    let inner = plist[start..end].trim();
    if inner.is_empty() {
        None
    } else {
        Some(&plist[start..end])
    }
}

fn xml_escape(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            other => escaped.push(other),
        }
    }
    escaped
}

#[cfg(test)]
mod tests {
    use super::render_macos_info_plist;
    use crate::config::{DesktopManifest, ServiceDependency};

    #[test]
    fn renders_macos_info_plist_with_schemes_and_merged_entries() {
        let manifest = DesktopManifest {
            package_name: "clash-phoenix".to_owned(),
            version: "2.6.1".to_owned(),
            description: "Clash Phoenix".to_owned(),
            license: Some("GPL-3.0-only".to_owned()),
            bundle_identifier: "io.github.georg1ewifey.clash-phoenix".to_owned(),
            service_dependency: ServiceDependency::Version("2.8.2".to_owned()),
        };
        let merge = concat!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
            "<plist version=\"1.0\"><dict>\n",
            "  <key>AssociatedBundleIdentifiers</key>\n",
            "  <array><string>io.github.clash-verge-rev.clash-verge-rev.service</string></array>\n",
            "</dict></plist>\n",
        );

        let plist = render_macos_info_plist(&manifest, Some(merge));
        assert!(plist.contains("<string>clash-phoenix</string>"));
        assert!(plist.contains("<string>2.6.1</string>"));
        assert!(plist.contains("<string>icon.icns</string>"));
        assert!(plist.contains("<string>clash</string>"));
        assert!(plist.contains("<string>clash-phoenix</string>"));
        assert!(plist.contains("<key>AssociatedBundleIdentifiers</key>"));
        assert!(plist.contains("io.github.clash-verge-rev.clash-verge-rev.service"));
    }
}
