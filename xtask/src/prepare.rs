use crate::{
    archive::{decompress_gzip, extract_tar_gz_named_files, extract_zip_matching_file, extract_zip_named_files},
    cli::PrepareArgs,
    config::{
        BuildProfile, DesktopManifest, ProductMetadata, ServiceDependency, WorkspaceLayout, is_usable_version,
        parse_mihomo_version_from_changelog, resolve_service_release,
    },
    download::{
        CacheManifest, DownloadClient, ExpectedFormat, MAX_DOWNLOAD_BYTES, VersionCache, sha256_hex, write_file_atomic,
    },
    target::{TargetOs, TargetSpec},
};
use anyhow::{Context as _, Result, bail};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

const MIHOMO_VERSION_URL: &str = "https://github.com/MetaCubeX/mihomo/releases/latest/download/version.txt";
const MIHOMO_RELEASE_URL_PREFIX: &str = "https://github.com/MetaCubeX/mihomo/releases/download";

const GEO_RESOURCES: &[RemoteResource] = &[
    RemoteResource {
        file_name: "Country.mmdb",
        download_url: "https://github.com/MetaCubeX/meta-rules-dat/releases/download/latest/country.mmdb",
        checksum_url: Some(
            "https://github.com/MetaCubeX/meta-rules-dat/releases/download/latest/country.mmdb.sha256sum",
        ),
        format: ExpectedFormat::Mmdb,
        executable: false,
    },
    RemoteResource {
        file_name: "ASN.mmdb",
        download_url: "https://github.com/MetaCubeX/meta-rules-dat/releases/download/latest/GeoLite2-ASN.mmdb",
        checksum_url: Some(
            "https://github.com/MetaCubeX/meta-rules-dat/releases/download/latest/GeoLite2-ASN.mmdb.sha256sum",
        ),
        format: ExpectedFormat::Mmdb,
        executable: false,
    },
    RemoteResource {
        file_name: "geosite.dat",
        download_url: "https://github.com/MetaCubeX/meta-rules-dat/releases/download/latest/geosite.dat",
        checksum_url: Some(
            "https://github.com/MetaCubeX/meta-rules-dat/releases/download/latest/geosite.dat.sha256sum",
        ),
        format: ExpectedFormat::GeoDat,
        executable: false,
    },
    RemoteResource {
        file_name: "geoip.dat",
        download_url: "https://github.com/MetaCubeX/meta-rules-dat/releases/download/latest/geoip.dat",
        checksum_url: Some("https://github.com/MetaCubeX/meta-rules-dat/releases/download/latest/geoip.dat.sha256sum"),
        format: ExpectedFormat::GeoDat,
        executable: false,
    },
];

const WINDOWS_LOOPBACK_RESOURCE: RemoteResource = RemoteResource {
    file_name: "enableLoopback.exe",
    download_url: "https://github.com/Kuingsmile/uwp-tool/releases/download/latest/enableLoopback.exe",
    checksum_url: None,
    format: ExpectedFormat::Executable(TargetOs::Windows),
    executable: false,
};

const MACOS_DNS_SCRIPTS: &[(&str, &str)] = &[
    ("set_dns.sh", "scripts/macos/set_dns.sh"),
    ("unset_dns.sh", "scripts/macos/unset_dns.sh"),
];

#[derive(Debug, Clone, Copy)]
struct RemoteResource {
    file_name: &'static str,
    download_url: &'static str,
    checksum_url: Option<&'static str>,
    format: ExpectedFormat,
    executable: bool,
}

/// Summary returned by [`prepare`].
#[derive(Debug, Clone)]
pub struct PrepareReport {
    pub target: TargetSpec,
    pub profile: BuildProfile,
    pub output_dir: PathBuf,
    pub updated: Vec<PathBuf>,
    pub skipped: Vec<PathBuf>,
}

/// Downloads, verifies, and stages Mihomo core, service binaries, and runtime resources.
///
pub async fn prepare(layout: &WorkspaceLayout, args: &PrepareArgs) -> Result<PrepareReport> {
    let target = TargetSpec::resolve(args.target.as_deref())?;
    let profile = if args.release {
        BuildProfile::Release
    } else {
        BuildProfile::Debug
    };
    let output_dir = layout.profile_dir(&target, profile);
    let resources_dir = layout.resources_dir(&target, profile);
    let service_dir = layout.service_dir(&target, profile);

    fs::create_dir_all(&output_dir).with_context(|| format!("failed to create {}", output_dir.display()))?;
    fs::create_dir_all(&resources_dir).with_context(|| format!("failed to create {}", resources_dir.display()))?;
    fs::create_dir_all(&service_dir).with_context(|| format!("failed to create {}", service_dir.display()))?;

    let desktop_manifest = DesktopManifest::load(layout)?;
    let manifest_path = layout
        .cache_dir
        .join(format!("manifest-{}-{}.json", profile.dir_name(), target.triple));
    let mut cache = CacheManifest::load(&manifest_path);
    let client = DownloadClient::new()?;

    let mut report = PrepareReport {
        target: target.clone(),
        profile,
        output_dir: output_dir.clone(),
        updated: Vec::new(),
        skipped: Vec::new(),
    };

    prepare_mihomo(
        layout,
        &target,
        &output_dir,
        args.force,
        &client,
        &mut cache,
        &mut report,
    )
    .await?;
    prepare_service_binaries(
        layout,
        &desktop_manifest.service_dependency,
        &target,
        &service_dir,
        args.force,
        &client,
        &mut cache,
        &mut report,
    )
    .await?;

    for resource in GEO_RESOURCES {
        prepare_remote_resource(resource, &resources_dir, args.force, &client, &mut cache, &mut report).await?;
    }

    match target.os {
        TargetOs::Windows => {
            prepare_remote_resource(
                &WINDOWS_LOOPBACK_RESOURCE,
                &resources_dir,
                args.force,
                &client,
                &mut cache,
                &mut report,
            )
            .await?;
        }
        TargetOs::Macos => {
            prepare_macos_scripts(layout, &resources_dir, args.force, &mut cache, &mut report)?;
        }
        TargetOs::Linux => {}
    }

    cache.save(&manifest_path)?;
    Ok(report)
}

async fn resolve_mihomo_version(layout: &WorkspaceLayout, force: bool, client: &DownloadClient) -> Result<String> {
    let changelog_path = layout.workspace_root.join("Changelog.md");
    if let Ok(changelog) = fs::read_to_string(&changelog_path)
        && let Some(pinned) = parse_mihomo_version_from_changelog(&changelog)
    {
        return Ok(pinned);
    }

    let version_cache_path = layout.cache_dir.join("version_cache.json");
    let mut version_cache = VersionCache::load(&version_cache_path);
    if !force
        && let Some(cached) = version_cache.get_fresh("mihomo")
        && is_usable_version(cached)
    {
        return Ok(cached.to_owned());
    }

    let fetched = client.fetch_text(MIHOMO_VERSION_URL).await?;
    let version = fetched.trim().to_owned();
    if !is_usable_version(&version) {
        bail!("upstream {MIHOMO_VERSION_URL} returned invalid version `{version}`");
    }
    let _ = version_cache.insert_and_save(&version_cache_path, "mihomo".to_owned(), version.clone());
    Ok(version)
}

async fn prepare_mihomo(
    layout: &WorkspaceLayout,
    target: &TargetSpec,
    output_dir: &Path,
    force: bool,
    client: &DownloadClient,
    cache: &mut CacheManifest,
    report: &mut PrepareReport,
) -> Result<()> {
    let version = resolve_mihomo_version(layout, force, client).await?;
    let archive_ext = target.os.mihomo_archive_ext();
    let archive_name = format!("{}-{version}.{archive_ext}", target.mihomo_asset_base);
    let url = format!("{MIHOMO_RELEASE_URL_PREFIX}/{version}/{archive_name}");
    let core_file_name = target.binary_name(ProductMetadata::DEFAULT.core_binary_name);
    let dest = output_dir.join(&core_file_name);
    let cache_key = format!("core:{core_file_name}");

    if !force && cache.is_up_to_date(&cache_key, &dest, &url, &version) {
        report.skipped.push(dest);
        return Ok(());
    }

    println!("Downloading Mihomo {version} ({})...", target.triple);
    let archive_bytes = client.fetch_bytes(&url, MAX_DOWNLOAD_BYTES).await?;
    let binary_bytes = match target.os {
        TargetOs::Windows => {
            ExpectedFormat::ZipArchive.verify(&archive_bytes, &archive_name)?;
            let preferred_exe = format!("{}.exe", target.mihomo_asset_base);
            extract_zip_matching_file(&archive_bytes, &preferred_exe, true)?
        }
        TargetOs::Macos | TargetOs::Linux => {
            ExpectedFormat::Gzip.verify(&archive_bytes, &archive_name)?;
            decompress_gzip(&archive_bytes)?
        }
    };

    ExpectedFormat::Executable(target.os).verify(&binary_bytes, &dest.display().to_string())?;
    let digest = sha256_hex(&binary_bytes);
    write_file_atomic(&dest, &binary_bytes, target.os.is_unix())?;
    cache.record(cache_key, url, version, digest);
    report.updated.push(dest);
    Ok(())
}

#[allow(
    clippy::too_many_arguments,
    reason = "internal staging helper keeps prepare() readable without introducing a speculative context DTO"
)]
async fn prepare_service_binaries(
    layout: &WorkspaceLayout,
    dependency: &ServiceDependency,
    target: &TargetSpec,
    service_dir: &Path,
    force: bool,
    client: &DownloadClient,
    cache: &mut CacheManifest,
    report: &mut PrepareReport,
) -> Result<()> {
    let binary_names: Vec<String> = ProductMetadata::DEFAULT
        .service_binaries
        .iter()
        .map(|stem| target.binary_name(stem))
        .collect();

    match dependency {
        ServiceDependency::LocalPath(local_dir) => {
            build_local_service_binaries(layout, local_dir, target, service_dir, &binary_names, cache, report)
        }
        ServiceDependency::Version(version) => {
            download_service_binaries(
                version,
                target,
                service_dir,
                &binary_names,
                force,
                client,
                cache,
                report,
            )
            .await
        }
    }
}

fn build_local_service_binaries(
    layout: &WorkspaceLayout,
    local_dir: &Path,
    target: &TargetSpec,
    service_dir: &Path,
    binary_names: &[String],
    cache: &mut CacheManifest,
    report: &mut PrepareReport,
) -> Result<()> {
    let manifest_path = local_dir.join("Cargo.toml");
    let target_dir = layout.target_dir.join("bundled-service");
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());

    println!(
        "Building local clash-verge-service-ipc from {}...",
        manifest_path.display()
    );
    let status = Command::new(&cargo)
        .arg("build")
        .arg("--manifest-path")
        .arg(&manifest_path)
        .arg("--target-dir")
        .arg(&target_dir)
        .args([
            "--target",
            target.triple,
            "--release",
            "--features",
            "standalone,client",
            "--bins",
        ])
        .status()
        .context("failed to invoke cargo for local clash-verge-service-ipc build")?;

    if !status.success() {
        bail!("local clash-verge-service-ipc build failed with status {status}");
    }

    let built_dir = target_dir.join(target.triple).join("release");
    let source_label = format!("local:{}", manifest_path.display());
    for name in binary_names {
        let src = built_dir.join(name);
        let bytes = fs::read(&src).with_context(|| format!("missing built service binary {}", src.display()))?;
        ExpectedFormat::Executable(target.os).verify(&bytes, name)?;
        let digest = sha256_hex(&bytes);
        let dest = service_dir.join(name);
        write_file_atomic(&dest, &bytes, target.os.is_unix())?;
        cache.record(
            format!("service:{name}"),
            source_label.clone(),
            "local".to_owned(),
            digest,
        );
        report.updated.push(dest);
    }
    Ok(())
}

#[allow(
    clippy::too_many_arguments,
    reason = "internal helper separating remote archive staging from local source builds"
)]
async fn download_service_binaries(
    version: &str,
    target: &TargetSpec,
    service_dir: &Path,
    binary_names: &[String],
    force: bool,
    client: &DownloadClient,
    cache: &mut CacheManifest,
    report: &mut PrepareReport,
) -> Result<()> {
    let release = resolve_service_release(version, target)?;
    let all_cached = !force
        && binary_names.iter().all(|name| {
            let dest = service_dir.join(name);
            cache.is_up_to_date(
                &format!("service:{name}"),
                &dest,
                &release.download_url,
                &release.version_tag,
            )
        });

    if all_cached {
        for name in binary_names {
            report.skipped.push(service_dir.join(name));
        }
        return Ok(());
    }

    println!(
        "Downloading clash-verge-service-ipc {} ({})...",
        release.version_tag, target.triple
    );
    let archive_bytes = client.fetch_bytes(&release.download_url, MAX_DOWNLOAD_BYTES).await?;
    let extracted = match target.os {
        TargetOs::Windows => {
            ExpectedFormat::ZipArchive.verify(&archive_bytes, &release.archive_file)?;
            extract_zip_named_files(&archive_bytes, binary_names)?
        }
        TargetOs::Macos | TargetOs::Linux => {
            ExpectedFormat::Gzip.verify(&archive_bytes, &release.archive_file)?;
            extract_tar_gz_named_files(&archive_bytes, binary_names)?
        }
    };

    for name in binary_names {
        let bytes = extracted
            .get(name)
            .with_context(|| format!("service binary `{name}` missing from {}", release.archive_file))?;
        ExpectedFormat::Executable(target.os).verify(bytes, name)?;
        let digest = sha256_hex(bytes);
        let dest = service_dir.join(name);
        write_file_atomic(&dest, bytes, target.os.is_unix())?;
        cache.record(
            format!("service:{name}"),
            release.download_url.clone(),
            release.version_tag.clone(),
            digest,
        );
        report.updated.push(dest);
    }

    Ok(())
}

async fn prepare_remote_resource(
    resource: &RemoteResource,
    resources_dir: &Path,
    force: bool,
    client: &DownloadClient,
    cache: &mut CacheManifest,
    report: &mut PrepareReport,
) -> Result<()> {
    let dest = resources_dir.join(resource.file_name);
    let cache_key = format!("resource:{}", resource.file_name);

    if !force && cache.is_up_to_date(&cache_key, &dest, resource.download_url, "latest") {
        report.skipped.push(dest);
        return Ok(());
    }

    println!("Downloading {}...", resource.file_name);
    let expected_sha256 = match resource.checksum_url {
        Some(url) => client.fetch_optional_sha256sum(url).await?,
        None => None,
    };

    let bytes = client.fetch_bytes(resource.download_url, MAX_DOWNLOAD_BYTES).await?;
    let actual_sha256 = sha256_hex(&bytes);
    if let Some(expected) = expected_sha256
        && actual_sha256 != expected
    {
        bail!(
            "SHA-256 mismatch for {}: expected {expected}, got {actual_sha256}",
            resource.file_name
        );
    }

    resource.format.verify(&bytes, resource.file_name)?;
    write_file_atomic(&dest, &bytes, resource.executable)?;
    cache.record(
        cache_key,
        resource.download_url.to_owned(),
        "latest".to_owned(),
        actual_sha256,
    );
    report.updated.push(dest);
    Ok(())
}

fn prepare_macos_scripts(
    layout: &WorkspaceLayout,
    resources_dir: &Path,
    force: bool,
    cache: &mut CacheManifest,
    report: &mut PrepareReport,
) -> Result<()> {
    for &(file_name, rel_source) in MACOS_DNS_SCRIPTS {
        let src = layout.workspace_root.join(rel_source);
        let bytes = fs::read(&src).with_context(|| format!("missing macOS helper script at {}", src.display()))?;
        ExpectedFormat::ShellScript.verify(&bytes, file_name)?;
        let src_digest = sha256_hex(&bytes);
        let dest = resources_dir.join(file_name);
        let cache_key = format!("resource:{file_name}");

        if !force && cache.is_up_to_date(&cache_key, &dest, rel_source, &src_digest) {
            report.skipped.push(dest);
            continue;
        }

        write_file_atomic(&dest, &bytes, true)?;
        cache.record(cache_key, rel_source.to_owned(), src_digest.clone(), src_digest);
        report.updated.push(dest);
    }
    Ok(())
}
