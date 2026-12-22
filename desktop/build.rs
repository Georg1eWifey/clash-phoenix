fn main() -> std::io::Result<()> {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=icons/icon.ico");
        winresource::WindowsResource::new()
            .set_icon("icons/icon.ico")
            .set("ProductName", "Clash Phoenix")
            .set("FileDescription", "Clash Phoenix")
            .compile()?;
    }
    println!("cargo:rerun-if-changed=locales");
    let mut entries = Vec::new();
    for directory in std::fs::read_dir("locales")? {
        let directory = directory?;
        if !directory.file_type()?.is_dir() {
            continue;
        }
        let lang = directory.file_name();
        let lang = lang.to_string_lossy();
        for file in std::fs::read_dir(directory.path())? {
            let file = file?.path();
            if file.extension().is_none_or(|ext| ext != "json") {
                continue;
            }
            let Some(name) = file.file_stem().and_then(|name| name.to_str()) else {
                continue;
            };
            entries.push(format!(r#"({lang:?}, {name:?}) => Some(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/locales/{lang}/{name}.json"))),"#));
        }
    }
    entries.sort();
    let out = std::env::var_os("OUT_DIR").ok_or_else(|| std::io::Error::other("missing OUT_DIR"))?;
    std::fs::write(
        std::path::PathBuf::from(out).join("locales.rs"),
        format!("match (language, section) {{ {} _ => None }}", entries.join("\n")),
    )?;
    Ok(())
}
