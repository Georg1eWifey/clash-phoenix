use flate2::{Compression, write::DeflateEncoder};
use serde_json::{Map, Value};
use std::{
    fs,
    io::{self, Write as _},
    path::{Path, PathBuf},
};

fn deflate_bytes(bytes: &[u8], dst: &Path) -> io::Result<()> {
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::best());
    encoder.write_all(bytes)?;
    let compressed = encoder.finish()?;
    fs::write(dst, compressed)
}

fn flatten_strings(prefix: &str, value: &Value, out: &mut Map<String, Value>) {
    match value {
        Value::Object(entries) => {
            for (key, child) in entries {
                let next = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}.{key}")
                };
                flatten_strings(&next, child, out);
            }
        }
        Value::String(text) if !text.is_empty() => {
            out.insert(prefix.to_owned(), Value::String(text.clone()));
        }
        _ => {}
    }
}

fn build_fonts(out_dir: &Path) -> io::Result<()> {
    for (src, dst) in [
        ("assets/fonts/MapleMono-NF-Regular.ttf", "maple_regular.deflate"),
        ("assets/fonts/MapleMono-NF-Bold.ttf", "maple_bold.deflate"),
        ("assets/fonts/TwemojiFlags.ttf", "twemoji_flags.deflate"),
    ] {
        println!("cargo:rerun-if-changed={src}");
        let raw = fs::read(src)?;
        deflate_bytes(&raw, &out_dir.join(dst))?;
    }
    Ok(())
}

fn build_locales(out_dir: &Path) -> io::Result<()> {
    println!("cargo:rerun-if-changed=locales");
    let mut entries = Vec::new();
    let mut keys = Vec::new();
    for directory in fs::read_dir("locales")? {
        let directory = directory?;
        if !directory.file_type()?.is_dir() {
            continue;
        }
        let lang = directory.file_name();
        let lang = lang.to_string_lossy();
        for file in fs::read_dir(directory.path())? {
            let file = file?.path();
            if file.extension().is_none_or(|ext| ext != "json") {
                continue;
            }
            let Some(name) = file.file_stem().and_then(|name| name.to_str()) else {
                continue;
            };
            let rel = format!("locales/{lang}/{name}.json");
            println!("cargo:rerun-if-changed={rel}");
            let source = fs::read_to_string(&file)?;
            let parsed: Value = serde_json::from_str(&source)
                .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, format!("{rel}: {err}")))?;
            let mut flat = Map::new();
            flatten_strings("", &parsed, &mut flat);
            if lang == "en" {
                keys.extend(flat.keys().map(|path| format!("{name}.{path}")));
            }
            let minified = serde_json::to_vec(&flat).map_err(io::Error::other)?;
            let asset = format!("locales_{lang}_{name}.deflate");
            deflate_bytes(&minified, &out_dir.join(&asset))?;
            entries.push(format!(
                r#"({lang:?}, {name:?}) => Some(include_bytes!(concat!(env!("OUT_DIR"), "/{asset}"))),"#
            ));
        }
    }
    keys.sort_unstable();
    fs::write(out_dir.join("locale_keys.rs"), format!("&{keys:?}"))?;
    entries.sort();
    fs::write(
        out_dir.join("locales.rs"),
        format!("match (language, section) {{ {} _ => None }}", entries.join("\n")),
    )?;
    Ok(())
}

fn main() -> io::Result<()> {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=icons/icon.ico");
        winresource::WindowsResource::new()
            .set_icon("icons/icon.ico")
            .set("ProductName", "Clash Phoenix")
            .set("FileDescription", "Clash Phoenix")
            .compile()?;
    }
    let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").ok_or_else(|| io::Error::other("missing OUT_DIR"))?);
    build_fonts(&out_dir)?;
    build_locales(&out_dir)?;
    Ok(())
}
