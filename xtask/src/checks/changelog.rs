//! Platform grouping of changelog entries.

use std::path::Path;

use anyhow::{Context as _, Result, bail};

const PLATFORMS: [(&str, &str); 3] = [("Windows", "🖥️"), ("macOS", "🍎"), ("Linux", "🐧")];
/// Heading order, as indexes into [`PLATFORMS`].
const GROUPS: [&[usize]; 6] = [&[0], &[1], &[2], &[0, 1], &[0, 2], &[1, 2]];

pub(super) const FILE: &str = "Changelog.md";

fn heading(group: &[usize]) -> String {
    let join = |pick: fn(&(&'static str, &'static str)) -> &'static str| {
        group
            .iter()
            .map(|index| pick(&PLATFORMS[*index]))
            .collect::<Vec<_>>()
            .join("/")
    };
    format!("**{} {}**", join(|platform| platform.1), join(|platform| platform.0))
}

/// The heading group of an entry, or `None` for the common area.
fn group_of(entry: &str) -> Option<usize> {
    let mentioned: Vec<usize> = (0..PLATFORMS.len())
        .filter(|index| entry.contains(PLATFORMS[*index].0))
        .collect();
    GROUPS.iter().position(|group| *group == mentioned)
}

fn regroup_block(block: &[&str], output: &mut Vec<String>) {
    let mut body = block;
    if let [first, rest @ ..] = body
        && first.starts_with("<summary>")
    {
        output.push((*first).to_owned());
        body = rest;
    }
    output.push(String::new());
    let entries: Vec<&str> = body.iter().copied().filter(|line| line.starts_with("- ")).collect();
    let select = |group: Option<usize>| {
        entries
            .iter()
            .filter(move |entry| group_of(entry) == group)
            .map(|entry| (*entry).to_owned())
    };
    output.extend(select(None));
    for (index, group) in GROUPS.iter().enumerate() {
        let mut selected = select(Some(index)).peekable();
        if selected.peek().is_some() {
            output.extend([String::new(), heading(group), String::new()]);
            output.extend(selected);
        }
    }
    output.push(String::new());
}

/// Groups entries of every `<details>` section under platform headings. Entries naming
/// all platforms or none stay above the headings. Idempotent.
fn regroup(text: &str) -> String {
    let lines: Vec<&str> = text.trim_end_matches('\n').split('\n').collect();
    let mut output = Vec::with_capacity(lines.len());
    let mut index = 0;
    while let Some(line) = lines.get(index) {
        output.push((*line).to_owned());
        index += 1;
        if *line != "<details>" {
            continue;
        }
        let Some(length) = lines[index..].iter().position(|line| *line == "</details>") else {
            continue;
        };
        regroup_block(&lines[index..index + length], &mut output);
        index += length;
    }
    output.join("\n") + "\n"
}

pub(super) fn check(text: &str) -> Result<()> {
    let text = text.replace("\r\n", "\n");
    let expected = regroup(&text);
    if text.trim_end_matches('\n') == expected.trim_end_matches('\n') {
        return Ok(());
    }
    let line = text
        .lines()
        .zip(expected.lines())
        .position(|(current, expected)| current != expected)
        .map_or_else(|| text.lines().count(), |index| index + 1);
    bail!("{FILE}:{line}: platform entries are not grouped; run `cargo xtask check changelog --fix`")
}

/// Rewrites the changelog, refusing to discard content the grouping cannot place.
pub(super) fn fix(root: &Path) -> Result<()> {
    let path = root.join(FILE);
    let source = std::fs::read_to_string(&path).with_context(|| format!("failed to read {}", path.display()))?;
    let text = source.replace("\r\n", "\n");
    let expected = regroup(&text);
    let headings: Vec<String> = GROUPS.iter().map(|group| heading(group)).collect();
    let content = |text: &str| {
        let mut lines: Vec<String> = text
            .lines()
            .filter(|line| !line.is_empty() && !headings.iter().any(|heading| heading == line))
            .map(str::to_owned)
            .collect();
        lines.sort();
        lines
    };
    if content(&text) != content(&expected) {
        bail!("{FILE}: a <details> section contains lines other than single-line entries; group it by hand");
    }
    let expected = if source.contains("\r\n") {
        expected.replace('\n', "\r\n")
    } else {
        expected
    };
    if expected != source {
        std::fs::write(&path, expected).with_context(|| format!("failed to write {}", path.display()))?;
        println!("Regrouped platform entries in {FILE}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_entries_in_heading_order_and_is_idempotent() {
        let source = "# v1\n- Linux outside\n<details>\n<summary>x</summary>\n\n- Linux/macOS a\n- all Windows macOS Linux\n- Windows b\n- plain\n\n</details>\n";
        let grouped = "# v1\n- Linux outside\n<details>\n<summary>x</summary>\n\n- all Windows macOS Linux\n- plain\n\n**🖥️ Windows**\n\n- Windows b\n\n**🍎/🐧 macOS/Linux**\n\n- Linux/macOS a\n\n</details>\n";
        assert_eq!(regroup(source), grouped);
        assert_eq!(regroup(grouped), grouped);
        assert!(check(source).is_err());
        assert!(check(&grouped.replace('\n', "\r\n")).is_ok());
    }
}
