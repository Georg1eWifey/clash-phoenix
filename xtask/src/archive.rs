use crate::download::MAX_DOWNLOAD_BYTES;
use anyhow::{Context as _, Result, bail};
use flate2::{Compression, GzBuilder, read::GzDecoder};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{BufWriter, Cursor, Read, Write},
    path::{Component, Path, PathBuf},
};
use zip::{CompressionMethod, DateTime, ZipArchive, ZipWriter, write::SimpleFileOptions};

/// Upper bound for any single extracted file to defend against zip/tar bombs (128 MiB).
const MAX_EXTRACTED_BYTES: usize = MAX_DOWNLOAD_BYTES;
const TAR_BLOCK_SIZE: usize = 512;

/// Decompresses a single `.gz` payload with an upper size limit.
pub(crate) fn decompress_gzip(bytes: &[u8]) -> Result<Vec<u8>> {
    let decoder = GzDecoder::new(Cursor::new(bytes));
    read_bounded(decoder, MAX_EXTRACTED_BYTES, "gzip payload")
}

/// Extracts a named file (or fallback single executable) from a `.zip` archive in memory.
pub(crate) fn extract_zip_matching_file(
    archive_bytes: &[u8],
    preferred_name: &str,
    allow_single_exe_fallback: bool,
) -> Result<Vec<u8>> {
    let mut archive = ZipArchive::new(Cursor::new(archive_bytes)).context("failed to open zip archive")?;
    let mut preferred_index = None;
    let mut fallback_index = None;

    for index in 0..archive.len() {
        let entry = archive
            .by_index(index)
            .with_context(|| format!("failed to inspect zip entry #{index}"))?;
        if !entry.is_file() {
            continue;
        }
        let Some(safe_path) = entry.enclosed_name() else {
            bail!("zip archive contains unsafe path at entry #{index}");
        };
        let Some(file_name) = safe_path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if file_name == preferred_name {
            preferred_index = Some(index);
            break;
        }
        if allow_single_exe_fallback
            && fallback_index.is_none()
            && (file_name.ends_with(".exe") || !file_name.contains('.'))
        {
            fallback_index = Some(index);
        }
    }

    let chosen = preferred_index
        .or(fallback_index)
        .with_context(|| format!("expected `{preferred_name}` not found in zip archive"))?;
    let entry = archive
        .by_index(chosen)
        .with_context(|| format!("failed to read `{preferred_name}` from zip archive"))?;
    read_bounded(entry, MAX_EXTRACTED_BYTES, preferred_name)
}

/// Extracts all requested files (matched by safe basename) from a `.zip` archive in memory.
pub(crate) fn extract_zip_named_files(
    archive_bytes: &[u8],
    required_names: &[String],
) -> Result<BTreeMap<String, Vec<u8>>> {
    let mut archive = ZipArchive::new(Cursor::new(archive_bytes)).context("failed to open zip archive")?;
    let mut extracted = BTreeMap::new();

    for index in 0..archive.len() {
        let entry = archive
            .by_index(index)
            .with_context(|| format!("failed to inspect zip entry #{index}"))?;
        if !entry.is_file() {
            continue;
        }
        let Some(safe_path) = entry.enclosed_name() else {
            bail!("zip archive contains unsafe path at entry #{index}");
        };
        let Some(file_name) = safe_path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if required_names.iter().any(|wanted| wanted == file_name) {
            let owned_name = file_name.to_owned();
            let contents = read_bounded(entry, MAX_EXTRACTED_BYTES, &owned_name)?;
            extracted.insert(owned_name, contents);
        }
    }

    for name in required_names {
        if !extracted.contains_key(name) {
            bail!("expected binary `{name}` not found in zip archive");
        }
    }

    Ok(extracted)
}

/// Extracts all requested regular files (matched by safe basename) from a `.tar.gz` archive.
///
/// Pure-Rust POSIX ustar / PAX / GNU-LongName reader; ignores symlinks and rejects path traversal.
pub(crate) fn extract_tar_gz_named_files(
    archive_bytes: &[u8],
    required_names: &[String],
) -> Result<BTreeMap<String, Vec<u8>>> {
    let mut decoder = GzDecoder::new(Cursor::new(archive_bytes));
    let mut extracted = BTreeMap::new();
    let mut pending = TarEntryOverrides::default();

    while let Some(header) = read_tar_header(&mut decoder)? {
        process_tar_entry(&mut decoder, &header, required_names, &mut pending, &mut extracted)?;
    }

    for name in required_names {
        if !extracted.contains_key(name) {
            bail!("expected binary `{name}` not found in tar.gz archive");
        }
    }

    Ok(extracted)
}

#[derive(Default)]
struct TarEntryOverrides {
    long_name: Option<String>,
    pax_size: Option<u64>,
}

fn process_tar_entry(
    decoder: &mut impl Read,
    header: &[u8; TAR_BLOCK_SIZE],
    required_names: &[String],
    pending: &mut TarEntryOverrides,
    extracted: &mut BTreeMap<String, Vec<u8>>,
) -> Result<()> {
    verify_tar_checksum(header)?;
    let typeflag = header[156];
    let raw_size = parse_tar_number(&header[124..136]).context("invalid size field in tar header")?;
    let size = pending.pax_size.take().unwrap_or(raw_size);
    let padding = tar_padding(size);

    match typeflag {
        b'L' => {
            let data = read_tar_payload(decoder, size, padding, 64 * 1024, "GNU longname")?;
            let path_str = String::from_utf8(trim_trailing_nul(&data).to_vec())
                .context("non-UTF-8 GNU longname entry in tar archive")?;
            pending.long_name = Some(path_str);
        }
        b'x' => {
            let data = read_tar_payload(decoder, size, padding, 64 * 1024, "PAX header")?;
            let (pax_path, pax_size) = parse_pax_records(&data);
            if let Some(path) = pax_path {
                pending.long_name = Some(path);
            }
            pending.pax_size = pax_size;
        }
        b'g' => skip_tar_payload(decoder, size, padding)?,
        b'0' | 0 => {
            let raw_path = pending.long_name.take().unwrap_or_else(|| parse_ustar_path(header));
            let safe_path = sanitize_archive_path(&raw_path)?;
            let matched_name = safe_path
                .file_name()
                .and_then(|name| name.to_str())
                .filter(|name| required_names.iter().any(|wanted| wanted == name))
                .map(str::to_owned);

            if let Some(name) = matched_name {
                let data = read_tar_payload(decoder, size, padding, MAX_EXTRACTED_BYTES, &name)?;
                extracted.insert(name, data);
            } else {
                skip_tar_payload(decoder, size, padding)?;
            }
        }
        _ => {
            pending.long_name = None;
            skip_tar_payload(decoder, size, padding)?;
        }
    }
    Ok(())
}

/// Entry descriptor for deterministic archive creation.
#[derive(Debug, Clone)]
pub(crate) struct ArchiveEntry {
    /// Forward-slash relative path inside the archive (must be sanitized).
    pub(crate) archive_path: String,
    /// Source file on disk.
    pub(crate) source_path: Option<PathBuf>,
    /// In-memory file contents (used when `source_path` is `None`).
    pub(crate) inline_bytes: Option<Vec<u8>>,
    /// Unix permission bits (`0o755` or `0o644`).
    pub(crate) unix_mode: u32,
}

impl ArchiveEntry {
    /// Creates an archive entry backed by a file on disk.
    pub(crate) const fn from_file(archive_path: String, source_path: PathBuf, executable: bool) -> Self {
        Self {
            archive_path,
            source_path: Some(source_path),
            inline_bytes: None,
            unix_mode: if executable { 0o755 } else { 0o644 },
        }
    }

    /// Creates an archive entry backed by in-memory bytes.
    pub(crate) const fn from_bytes(archive_path: String, bytes: Vec<u8>, executable: bool) -> Self {
        Self {
            archive_path,
            source_path: None,
            inline_bytes: Some(bytes),
            unix_mode: if executable { 0o755 } else { 0o644 },
        }
    }

    fn read_bytes(&self) -> Result<Vec<u8>> {
        if let Some(bytes) = &self.inline_bytes {
            return Ok(bytes.clone());
        }
        let path = self
            .source_path
            .as_ref()
            .context("archive entry has neither source_path nor inline_bytes")?;
        std::fs::read(path).with_context(|| format!("failed to read {}", path.display()))
    }
}

/// Writes a deterministic `.zip` archive (sorted paths, fixed DOS timestamp, Deflated).
pub(crate) fn write_deterministic_zip(dest: &Path, entries: &[ArchiveEntry]) -> Result<()> {
    let mut sorted: Vec<&ArchiveEntry> = entries.iter().collect();
    sorted.sort_by(|left, right| left.archive_path.cmp(&right.archive_path));

    let file = File::create(dest).with_context(|| format!("failed to create zip file {}", dest.display()))?;
    let mut writer = ZipWriter::new(BufWriter::new(file));

    for entry in sorted {
        sanitize_archive_path(&entry.archive_path)?;
        let options = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .last_modified_time(DateTime::default())
            .unix_permissions(entry.unix_mode);
        writer
            .start_file(&entry.archive_path, options)
            .with_context(|| format!("failed to start zip entry `{}`", entry.archive_path))?;
        let bytes = entry.read_bytes()?;
        writer
            .write_all(&bytes)
            .with_context(|| format!("failed to write zip entry `{}`", entry.archive_path))?;
    }

    let mut inner = writer.finish().context("failed to finalize zip archive")?;
    inner.flush().context("failed to flush zip archive")?;
    Ok(())
}

/// Writes a deterministic `.tar.gz` archive (sorted paths, `mtime = 0`, POSIX ustar + PAX long paths).
pub(crate) fn write_deterministic_tar_gz(dest: &Path, entries: &[ArchiveEntry]) -> Result<()> {
    let mut sorted: Vec<&ArchiveEntry> = entries.iter().collect();
    sorted.sort_by(|left, right| left.archive_path.cmp(&right.archive_path));

    let file = File::create(dest).with_context(|| format!("failed to create tar.gz file {}", dest.display()))?;
    let mut encoder = GzBuilder::new()
        .mtime(0)
        .write(BufWriter::new(file), Compression::default());

    for entry in sorted {
        sanitize_archive_path(&entry.archive_path)?;
        let bytes = entry.read_bytes()?;
        write_tar_entry(&mut encoder, &entry.archive_path, entry.unix_mode, &bytes)?;
    }

    // Standard POSIX tar end-of-archive marker: two 512-byte zero blocks.
    encoder
        .write_all(&[0_u8; TAR_BLOCK_SIZE * 2])
        .context("failed to write tar trailer")?;
    let mut inner = encoder.finish().context("failed to finalize gzip stream")?;
    inner.flush().context("failed to flush tar.gz archive")?;
    Ok(())
}

fn write_tar_entry(writer: &mut impl Write, archive_path: &str, unix_mode: u32, bytes: &[u8]) -> Result<()> {
    let size = u64::try_from(bytes.len()).context("tar entry size overflow")?;
    let (prefix, name) = match split_ustar_path(archive_path) {
        Some(parts) => parts,
        None => {
            write_pax_path_header(writer, archive_path)?;
            let fallback_name = truncate_utf8_bytes(archive_path, 100);
            ("", fallback_name)
        }
    };

    let header = build_ustar_header(prefix, name, unix_mode, size, b'0')?;
    writer
        .write_all(&header)
        .with_context(|| format!("failed to write tar header for `{archive_path}`"))?;
    writer
        .write_all(bytes)
        .with_context(|| format!("failed to write tar data for `{archive_path}`"))?;

    let pad = tar_padding(size);
    if pad > 0 {
        let zeros = [0_u8; TAR_BLOCK_SIZE];
        writer
            .write_all(&zeros[..pad])
            .with_context(|| format!("failed to write tar padding for `{archive_path}`"))?;
    }
    Ok(())
}

fn write_pax_path_header(writer: &mut impl Write, archive_path: &str) -> Result<()> {
    let record = format_pax_record("path", archive_path);
    let record_bytes = record.as_bytes();
    let size = u64::try_from(record_bytes.len()).context("PAX header size overflow")?;
    let header = build_ustar_header("", "PaxHeader", 0o644, size, b'x')?;
    writer.write_all(&header).context("failed to write PAX tar header")?;
    writer
        .write_all(record_bytes)
        .context("failed to write PAX tar payload")?;
    let pad = tar_padding(size);
    if pad > 0 {
        let zeros = [0_u8; TAR_BLOCK_SIZE];
        writer
            .write_all(&zeros[..pad])
            .context("failed to write PAX tar padding")?;
    }
    Ok(())
}

fn format_pax_record(key: &str, value: &str) -> String {
    let body = format!(" {key}={value}\n");
    let mut total_len = body.len() + 1;
    loop {
        let candidate = format!("{total_len}{body}");
        if candidate.len() == total_len {
            return candidate;
        }
        total_len = candidate.len();
    }
}

fn split_ustar_path(path: &str) -> Option<(&str, &str)> {
    if path.len() <= 100 {
        return Some(("", path));
    }
    if path.len() > 256 {
        return None;
    }
    for (idx, ch) in path.char_indices() {
        if ch == '/' {
            let prefix = &path[..idx];
            let name = &path[idx + 1..];
            if prefix.len() <= 155 && !name.is_empty() && name.len() <= 100 {
                return Some((prefix, name));
            }
        }
    }
    None
}

fn truncate_utf8_bytes(value: &str, max_bytes: usize) -> &str {
    if value.len() <= max_bytes {
        return value;
    }
    let mut end = max_bytes;
    while end > 0 && !value.is_char_boundary(end) {
        end -= 1;
    }
    &value[..end]
}

fn build_ustar_header(prefix: &str, name: &str, mode: u32, size: u64, typeflag: u8) -> Result<[u8; TAR_BLOCK_SIZE]> {
    let mut header = [0_u8; TAR_BLOCK_SIZE];
    if name.len() > 100 || prefix.len() > 155 {
        bail!("tar entry name exceeds ustar bounds: `{prefix}/{name}`");
    }
    header[..name.len()].copy_from_slice(name.as_bytes());
    write_octal_field(&mut header[100..108], u64::from(mode & 0o7777))?;
    write_octal_field(&mut header[108..116], 0)?; // uid
    write_octal_field(&mut header[116..124], 0)?; // gid
    write_octal_field(&mut header[124..136], size)?;
    write_octal_field(&mut header[136..148], 0)?; // deterministic mtime = 0
    header[148..156].fill(b' ');
    header[156] = typeflag;
    header[257..263].copy_from_slice(b"ustar\0");
    header[263..265].copy_from_slice(b"00");
    header[345..345 + prefix.len()].copy_from_slice(prefix.as_bytes());

    let checksum: u32 = header.iter().map(|byte| u32::from(*byte)).sum();
    let checksum_str = format!("{checksum:06o}\0 ");
    header[148..156].copy_from_slice(checksum_str.as_bytes());
    Ok(header)
}

fn write_octal_field(field: &mut [u8], value: u64) -> Result<()> {
    let digits = field.len() - 1;
    let formatted = format!("{value:0digits$o}");
    if formatted.len() > digits {
        bail!("value {value} exceeds {digits}-digit octal tar header field");
    }
    field[..digits].copy_from_slice(formatted.as_bytes());
    field[digits] = 0;
    Ok(())
}

fn read_bounded(reader: impl Read, max_bytes: usize, label: &str) -> Result<Vec<u8>> {
    let limit = u64::try_from(max_bytes).unwrap_or(u64::MAX).saturating_add(1);
    let mut limited = reader.take(limit);
    let mut output = Vec::new();
    limited
        .read_to_end(&mut output)
        .with_context(|| format!("failed to extract {label}"))?;
    if output.len() > max_bytes {
        bail!("{label} exceeds maximum extracted size of {max_bytes} bytes");
    }
    Ok(output)
}

fn read_tar_header(reader: &mut impl Read) -> Result<Option<[u8; TAR_BLOCK_SIZE]>> {
    let mut block = [0_u8; TAR_BLOCK_SIZE];
    let mut filled = 0;
    while filled < TAR_BLOCK_SIZE {
        let read = reader
            .read(&mut block[filled..])
            .context("failed to read tar header block")?;
        if read == 0 {
            if filled == 0 {
                return Ok(None);
            }
            bail!("truncated tar header block ({filled} of {TAR_BLOCK_SIZE} bytes)");
        }
        filled += read;
    }

    if block.iter().all(|byte| *byte == 0) {
        return Ok(None);
    }
    Ok(Some(block))
}

fn verify_tar_checksum(header: &[u8; TAR_BLOCK_SIZE]) -> Result<()> {
    let stored = parse_tar_number(&header[148..156]).context("invalid checksum field in tar header")?;
    let mut unsigned_sum = 0_u64;
    let mut signed_sum = 0_i64;
    for (index, &byte) in header.iter().enumerate() {
        let effective = if (148..156).contains(&index) { b' ' } else { byte };
        unsigned_sum += u64::from(effective);
        signed_sum += i64::from(i8::from_ne_bytes([effective]));
    }
    let matches_unsigned = stored == unsigned_sum;
    let matches_signed = u64::try_from(signed_sum).is_ok_and(|sum| sum == stored);
    if !matches_unsigned && !matches_signed {
        bail!("tar header checksum mismatch (stored {stored}, computed {unsigned_sum})");
    }
    Ok(())
}

fn parse_tar_number(field: &[u8]) -> Result<u64> {
    if field.first().is_some_and(|first| first & 0x80 != 0) {
        // GNU base-256 big-endian encoding.
        let mut value = u64::from(field[0] & 0x7f);
        for &byte in &field[1..] {
            value = value.checked_shl(8).context("tar base-256 number overflow")? | u64::from(byte);
        }
        return Ok(value);
    }

    let trimmed = std::str::from_utf8(field)
        .context("non-UTF-8 numeric field in tar header")?
        .trim_matches(|ch: char| ch == '\0' || ch.is_ascii_whitespace());
    if trimmed.is_empty() {
        return Ok(0);
    }
    u64::from_str_radix(trimmed, 8).with_context(|| format!("invalid octal tar number `{trimmed}`"))
}

fn parse_ustar_path(header: &[u8; TAR_BLOCK_SIZE]) -> String {
    let name = String::from_utf8_lossy(trim_trailing_nul(&header[..100]));
    let prefix = String::from_utf8_lossy(trim_trailing_nul(&header[345..500]));
    if prefix.is_empty() {
        name.into_owned()
    } else {
        format!("{prefix}/{name}")
    }
}

fn trim_trailing_nul(bytes: &[u8]) -> &[u8] {
    match bytes.iter().position(|byte| *byte == 0) {
        Some(pos) => &bytes[..pos],
        None => bytes,
    }
}

fn parse_pax_records(data: &[u8]) -> (Option<String>, Option<u64>) {
    let mut path = None;
    let mut size = None;
    let mut cursor = data;

    while !cursor.is_empty() {
        let Some(space) = cursor.iter().position(|byte| *byte == b' ') else {
            break;
        };
        let Ok(len_str) = std::str::from_utf8(&cursor[..space]) else {
            break;
        };
        let Ok(record_len) = len_str.parse::<usize>() else {
            break;
        };
        if record_len == 0 || record_len > cursor.len() || record_len <= space + 1 {
            break;
        }
        let record = &cursor[space + 1..record_len];
        let trimmed = record.strip_suffix(b"\n").unwrap_or(record);
        if let Ok(kv) = std::str::from_utf8(trimmed)
            && let Some((key, value)) = kv.split_once('=')
        {
            if key == "path" {
                path = Some(value.to_owned());
            } else if key == "size" {
                size = value.parse::<u64>().ok();
            }
        }
        cursor = &cursor[record_len..];
    }

    (path, size)
}

const fn tar_padding(size: u64) -> usize {
    let remainder = (size % TAR_BLOCK_SIZE as u64) as usize;
    if remainder == 0 { 0 } else { TAR_BLOCK_SIZE - remainder }
}

fn read_tar_payload(
    reader: &mut impl Read,
    size: u64,
    padding: usize,
    max_bytes: usize,
    label: &str,
) -> Result<Vec<u8>> {
    let byte_len =
        usize::try_from(size).with_context(|| format!("tar entry `{label}` size ({size}) overflows memory"))?;
    if byte_len > max_bytes {
        bail!("tar entry `{label}` ({byte_len} bytes) exceeds limit of {max_bytes} bytes");
    }

    let mut data = vec![0_u8; byte_len];
    reader
        .read_exact(&mut data)
        .with_context(|| format!("truncated tar payload for `{label}`"))?;
    if padding > 0 {
        let mut discard = [0_u8; TAR_BLOCK_SIZE];
        reader
            .read_exact(&mut discard[..padding])
            .with_context(|| format!("truncated tar padding for `{label}`"))?;
    }
    Ok(data)
}

fn skip_tar_payload(reader: &mut impl Read, size: u64, padding: usize) -> Result<()> {
    let total = size
        .checked_add(u64::try_from(padding).unwrap_or(0))
        .context("tar skip length overflow")?;
    let mut remaining = total;
    let mut scratch = [0_u8; 8192];
    while remaining > 0 {
        let to_read = usize::try_from(remaining.min(scratch.len() as u64)).unwrap_or(scratch.len());
        let read = reader
            .read(&mut scratch[..to_read])
            .context("failed while skipping tar payload")?;
        if read == 0 {
            bail!("unexpected EOF while skipping tar payload");
        }
        remaining -= u64::try_from(read).unwrap_or(0);
    }
    Ok(())
}

/// Validates that an archive entry path is relative and contains no traversal components.
pub(crate) fn sanitize_archive_path(raw: &str) -> Result<PathBuf> {
    if raw.is_empty() || raw.contains('\0') {
        bail!("archive entry contains empty or NUL path");
    }
    let normalized = raw.replace('\\', "/");
    let path = Path::new(&normalized);
    let mut parts = Vec::new();

    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::Normal(part) => parts.push(part),
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                bail!("archive entry contains unsafe path `{raw}`");
            }
        }
    }

    if parts.is_empty() {
        bail!("archive entry resolves to empty path `{raw}`");
    }
    Ok(parts.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::{
        ArchiveEntry, extract_tar_gz_named_files, extract_zip_named_files, sanitize_archive_path,
        write_deterministic_tar_gz, write_deterministic_zip,
    };
    use std::path::PathBuf;

    #[test]
    fn rejects_unsafe_archive_paths() {
        assert!(sanitize_archive_path("../evil").is_err());
        assert!(sanitize_archive_path("/etc/passwd").is_err());
        assert!(sanitize_archive_path("a/../../b").is_err());
        assert_eq!(
            sanitize_archive_path("./bin/clash-verge-service").ok(),
            Some(PathBuf::from("bin/clash-verge-service"))
        );
    }

    #[test]
    fn round_trips_deterministic_tar_gz_including_long_paths() -> anyhow::Result<()> {
        let dir = std::env::temp_dir().join(format!("xtask-tar-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let out_a = dir.join("a.tar.gz");
        let out_b = dir.join("b.tar.gz");

        let long_dir = "a".repeat(120);
        let entries = vec![
            ArchiveEntry::from_bytes(format!("{long_dir}/clash-verge-service"), b"service-bin".to_vec(), true),
            ArchiveEntry::from_bytes(
                "pkg/clash-verge-service-install".to_owned(),
                b"install-bin".to_vec(),
                true,
            ),
        ];

        write_deterministic_tar_gz(&out_a, &entries)?;
        write_deterministic_tar_gz(&out_b, &entries)?;

        let bytes_a = std::fs::read(&out_a)?;
        let bytes_b = std::fs::read(&out_b)?;
        assert_eq!(bytes_a, bytes_b, "tar.gz output must be deterministic");

        let extracted = extract_tar_gz_named_files(
            &bytes_a,
            &[
                "clash-verge-service".to_owned(),
                "clash-verge-service-install".to_owned(),
            ],
        )?;
        assert_eq!(extracted["clash-verge-service"], b"service-bin");
        assert_eq!(extracted["clash-verge-service-install"], b"install-bin");

        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn round_trips_deterministic_zip() -> anyhow::Result<()> {
        let dir = std::env::temp_dir().join(format!("xtask-zip-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let out_a = dir.join("a.zip");
        let out_b = dir.join("b.zip");

        let entries = vec![
            ArchiveEntry::from_bytes("clash-phoenix.exe".to_owned(), b"MZ-app".to_vec(), true),
            ArchiveEntry::from_bytes("resources/Country.mmdb".to_owned(), b"mmdb-bytes".to_vec(), false),
        ];

        write_deterministic_zip(&out_a, &entries)?;
        write_deterministic_zip(&out_b, &entries)?;

        let bytes_a = std::fs::read(&out_a)?;
        let bytes_b = std::fs::read(&out_b)?;
        assert_eq!(bytes_a, bytes_b, "zip output must be deterministic");

        let extracted = extract_zip_named_files(&bytes_a, &["Country.mmdb".to_owned()])?;
        assert_eq!(extracted["Country.mmdb"], b"mmdb-bytes");

        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}
