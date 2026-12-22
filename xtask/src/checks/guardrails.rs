//! Source rules the compiler cannot express.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, Result, bail};
use serde_json::Value;

struct Rule {
    description: &'static str,
    patterns: &'static [&'static str],
    applies: fn(&str) -> bool,
}

/// Paths are relative to `desktop/src` and slash-separated.
const RULES: [Rule; 4] = [
    Rule {
        description: "feat must not call Handle::refresh",
        patterns: &["Handle::refresh"],
        applies: |path| path.starts_with("feat/"),
    },
    Rule {
        description: "only core/notify may call notice_message",
        patterns: &["notice_message("],
        applies: |path| !path.starts_with("core/notify"),
    },
    Rule {
        description: "update flags must not be chained by hand",
        patterns: &["determine_update_flags", "UpdateFlags"],
        applies: |_| true,
    },
    Rule {
        description: "GPUI belongs to desktop.rs and ui/",
        patterns: &["gpui::", "gpui_component", "gpui_platform", "gpui_kit"],
        applies: |path| path != "desktop.rs" && path != "ui.rs" && !path.starts_with("ui/"),
    },
];

fn files(dir: &Path, extension: &str) -> Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_owned()];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(&dir).with_context(|| format!("failed to read {}", dir.display()))? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                pending.push(entry.path());
            } else if entry.path().extension().is_some_and(|found| found == extension) {
                found.push(entry.path());
            }
        }
    }
    if found.is_empty() {
        bail!("no .{extension} files under {}", dir.display());
    }
    found.sort();
    Ok(found)
}

fn relative(path: &Path, base: &Path) -> Result<String> {
    Ok(path.strip_prefix(base)?.to_string_lossy().replace('\\', "/"))
}

fn violations(path: &str, source: &str) -> Vec<String> {
    let mut found = Vec::new();
    for rule in RULES.iter().filter(|rule| (rule.applies)(path)) {
        for (index, line) in source.lines().enumerate() {
            if rule.patterns.iter().any(|pattern| line.contains(pattern)) {
                found.push(format!("desktop/src/{path}:{}: {}", index + 1, rule.description));
            }
        }
    }
    found
}

pub(super) fn check_sources(root: &Path) -> Result<()> {
    let base = root.join("desktop/src");
    let mut found = Vec::new();
    for file in files(&base, "rs")? {
        let source = fs::read_to_string(&file).with_context(|| format!("failed to read {}", file.display()))?;
        found.extend(violations(&relative(&file, &base)?, &source));
    }
    report("Backend guardrails", &found)
}

type Catalog = BTreeMap<String, bool>;

/// Records every leaf of a locale file and whether it is a string.
fn flatten(prefix: &str, value: &Value, catalog: &mut Catalog) {
    if let Value::Object(entries) = value {
        for (key, value) in entries {
            flatten(&format!("{prefix}.{key}"), value, catalog);
        }
    } else {
        catalog.insert(prefix.to_owned(), value.is_string());
    }
}

fn compare_locale(language: &str, reference: &Catalog, catalog: &Catalog) -> Vec<String> {
    let mut found = Vec::new();
    for key in reference.keys().filter(|key| !catalog.contains_key(*key)) {
        found.push(format!("desktop/locales/{language}: missing {key}"));
    }
    for (key, is_string) in catalog {
        if !reference.contains_key(key) {
            found.push(format!("desktop/locales/{language}: {key} is not in en"));
        }
        if !is_string {
            found.push(format!("desktop/locales/{language}: {key} is not a string"));
        }
    }
    found
}

/// Requires every app language to define exactly the English keys.
pub(super) fn check_locales(root: &Path) -> Result<()> {
    let base = root.join("desktop/locales");
    let mut catalogs = BTreeMap::<String, Catalog>::new();
    for file in files(&base, "json")? {
        let path = relative(&file, &base)?;
        let (language, section) = path
            .strip_suffix(".json")
            .and_then(|path| path.split_once('/'))
            .with_context(|| format!("unexpected locale file: {path}"))?;
        let source = fs::read_to_string(&file).with_context(|| format!("failed to read {}", file.display()))?;
        let value = serde_json::from_str(&source).with_context(|| format!("invalid JSON in desktop/locales/{path}"))?;
        flatten(section, &value, catalogs.entry(language.to_owned()).or_default());
    }
    let reference = catalogs.get("en").context("desktop/locales/en is missing")?;
    let found: Vec<String> = catalogs
        .iter()
        .flat_map(|(language, catalog)| compare_locale(language, reference, catalog))
        .collect();
    report("Locale parity", &found)
}

fn report(check: &str, found: &[String]) -> Result<()> {
    if found.is_empty() {
        println!("{check}: no violations");
        return Ok(());
    }
    for violation in found {
        eprintln!("{violation}");
    }
    bail!("{check}: {} violation(s)", found.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_rules_respect_their_owners() {
        for (path, line, count) in [
            ("feat/dns.rs", "Handle::refresh();", 1),
            ("cmd/dns.rs", "Handle::refresh();", 0),
            ("feat/dns.rs", "notice_message(a)", 1),
            ("core/notify/handle.rs", "notice_message(a)", 0),
            ("config/verge.rs", "UpdateFlags::DNS", 1),
            ("core/tray/mod.rs", "use gpui::App;", 1),
            ("ui/home.rs", "use gpui::App;", 0),
        ] {
            assert_eq!(violations(path, line).len(), count, "{path}: {line}");
        }
    }

    #[test]
    fn locale_differences_are_reported() -> Result<()> {
        let mut english = Catalog::new();
        flatten(
            "home",
            &serde_json::from_str(r#"{"a":{"b":"x"},"c":"y"}"#)?,
            &mut english,
        );
        let mut other = Catalog::new();
        flatten("home", &serde_json::from_str(r#"{"a":{"b":1},"d":"y"}"#)?, &mut other);
        assert!(compare_locale("en", &english, &english).is_empty());
        assert_eq!(compare_locale("de", &english, &other).len(), 3);
        Ok(())
    }
}
