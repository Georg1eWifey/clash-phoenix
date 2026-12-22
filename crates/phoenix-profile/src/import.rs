use crate::{IProfiles, PrfItem, PrfOption, ProfileImportError, is_valid_profile_filename};
use std::collections::HashSet;
use tristr::alias::String;

const GLOBAL_COMPANION_UIDS: [&str; 2] = ["Merge", "Script"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileFileCopy {
    pub source_file: String,
    pub target_file: String,
    pub replace_existing: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedProfileFile {
    pub uid: String,
    pub name: Option<String>,
    pub file: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ProfileImportPlan {
    pub merged: IProfiles,
    pub files_to_copy: Vec<ProfileFileCopy>,
    pub imported_remote: usize,
    pub imported_local: usize,
    pub skipped_existing: usize,
    pub skipped_missing: Vec<SkippedProfileFile>,
    pub skipped_file_conflict: Vec<SkippedProfileFile>,
}

fn is_user_profile(item: &PrfItem) -> bool {
    matches!(item.itype.as_deref(), Some("remote" | "local"))
}

fn companion_uids(item: &PrfItem) -> impl Iterator<Item = &str> {
    item.option
        .iter()
        .flat_map(|opt| {
            [
                opt.merge.as_deref(),
                opt.script.as_deref(),
                opt.rules.as_deref(),
                opt.proxies.as_deref(),
                opt.groups.as_deref(),
            ]
        })
        .flatten()
        .filter(|uid| !uid.is_empty() && !GLOBAL_COMPANION_UIDS.contains(uid))
}

/// An extension that did not come along is created again when it is needed, unless its uid stays behind.
fn drop_unknown_companions(option: &mut PrfOption, is_known: impl Fn(&str) -> bool) {
    for slot in [
        &mut option.merge,
        &mut option.script,
        &mut option.rules,
        &mut option.proxies,
        &mut option.groups,
    ] {
        let unknown = |uid: &str| !uid.is_empty() && !GLOBAL_COMPANION_UIDS.contains(&uid) && !is_known(uid);
        if slot.as_deref().is_some_and(unknown) {
            *slot = None;
        }
    }
}

fn validate_file<'a>(uid: &str, file: Option<&'a str>) -> Result<Option<&'a str>, ProfileImportError> {
    let Some(file) = file else {
        return Ok(None);
    };
    if !is_valid_profile_filename(file) {
        return Err(ProfileImportError::InvalidFile {
            uid: uid.to_owned(),
            file: file.to_owned(),
        });
    }
    Ok(Some(file))
}

fn skipped_entry(item: &PrfItem, uid: &str) -> SkippedProfileFile {
    SkippedProfileFile {
        uid: uid.into(),
        name: item.name.clone(),
        file: item.file.clone(),
    }
}

impl IProfiles {
    pub fn has_user_profiles(&self) -> bool {
        self.items.iter().flatten().any(is_user_profile)
    }

    /// Returns `(remote_count, local_count)` among items in `profiles.yaml`.
    pub fn user_profile_counts(&self) -> (usize, usize) {
        let mut remote = 0;
        let mut local = 0;
        for item in self.items.iter().flatten() {
            match item.itype.as_deref() {
                Some("remote") => remote += 1,
                Some("local") => local += 1,
                _ => {}
            }
        }
        (remote, local)
    }

    /// Plans an additive import from `source` into `self` without mutating either input.
    ///
    /// - Appends `local`/`remote` profiles whose `uid` does not already exist in `self`, together with
    ///   referenced companion items (`merge`, `script`, `rules`, `proxies`, `groups`).
    /// - Replaces global `Merge` and `Script` items only when `self` has no `local`/`remote` profile.
    /// - Rejects path separators or invalid filenames on any item selected for import.
    /// - Skips profiles or companions whose source file is missing (recorded in `skipped_missing`).
    /// - Never overwrites an existing Phoenix profile file (except replacing Phoenix's own global
    ///   `Merge`/`Script` file when `self` had no user profiles).
    /// - Sets `current` to `source.current` only when `self.current` is `None`.
    pub fn plan_additive_import(
        &self,
        source: &Self,
        source_file_exists: impl Fn(&str) -> bool,
        target_file_exists: impl Fn(&str) -> bool,
    ) -> Result<ProfileImportPlan, ProfileImportError> {
        let target_had_user_profiles = self.has_user_profiles();
        let mut merged = self.clone();
        let merged_items = merged.items.get_or_insert_with(Vec::new);

        let mut known_uids: HashSet<std::string::String> = merged_items
            .iter()
            .filter_map(|item| item.uid.as_deref().map(str::to_owned))
            .collect();
        let mut planned_files: HashSet<std::string::String> = HashSet::new();
        let mut files_to_copy = Vec::new();
        let mut imported_remote = 0;
        let mut imported_local = 0;
        let mut skipped_existing = 0;
        let mut skipped_missing = Vec::new();
        let mut skipped_file_conflict = Vec::new();
        let mut first_imported_uid: Option<String> = None;

        // Replace global Merge and Script only when Phoenix had no local/remote profile.
        if !target_had_user_profiles {
            for global_uid in GLOBAL_COMPANION_UIDS {
                let Ok(src_global) = source.get_item(global_uid) else {
                    continue;
                };
                let Some(src_file) = validate_file(global_uid, src_global.file.as_deref())? else {
                    skipped_missing.push(skipped_entry(src_global, global_uid));
                    continue;
                };
                if !source_file_exists(src_file) {
                    skipped_missing.push(skipped_entry(src_global, global_uid));
                    continue;
                }

                let existing_pos = merged_items
                    .iter()
                    .position(|item| item.uid.as_deref() == Some(global_uid));
                let existing_global_file = existing_pos
                    .and_then(|pos| merged_items[pos].file.as_deref())
                    .map(str::to_owned);
                let replacing_own_file = existing_global_file.as_deref() == Some(src_file);

                if (!replacing_own_file && target_file_exists(src_file)) || planned_files.contains(src_file) {
                    skipped_file_conflict.push(skipped_entry(src_global, global_uid));
                    continue;
                }

                let mut replacement = src_global.clone();
                replacement.file_data = None;
                if let Some(pos) = existing_pos {
                    merged_items[pos] = replacement;
                } else {
                    merged_items.push(replacement);
                    known_uids.insert(global_uid.to_owned());
                }
                planned_files.insert(src_file.to_owned());
                files_to_copy.push(ProfileFileCopy {
                    source_file: src_file.into(),
                    target_file: src_file.into(),
                    replace_existing: replacing_own_file,
                });
            }
        }

        for item in source.items.iter().flatten().filter(|item| is_user_profile(item)) {
            let Some(uid) = item.uid.as_deref().filter(|uid| !uid.is_empty()) else {
                continue;
            };
            if known_uids.contains(uid) {
                skipped_existing += 1;
                continue;
            }
            let Some(file) = validate_file(uid, item.file.as_deref())? else {
                skipped_missing.push(skipped_entry(item, uid));
                continue;
            };
            if !source_file_exists(file) {
                skipped_missing.push(skipped_entry(item, uid));
                continue;
            }
            if target_file_exists(file) || planned_files.contains(file) {
                skipped_file_conflict.push(skipped_entry(item, uid));
                continue;
            }

            // Stage companions referenced by this profile before committing the profile itself,
            // so an invalid companion filename rejects before partial mutations.
            let mut staged_companions = Vec::new();
            let mut staged_companion_files = Vec::new();
            let mut staged_missing = Vec::new();
            let mut staged_conflicts = Vec::new();
            let mut seen_comp_uids = HashSet::new();
            let mut seen_comp_files = HashSet::new();
            seen_comp_files.insert(file.to_owned());

            for comp_uid in companion_uids(item) {
                if known_uids.contains(comp_uid) || !seen_comp_uids.insert(comp_uid.to_owned()) {
                    continue;
                }
                let Ok(comp_item) = source.get_item(comp_uid) else {
                    continue;
                };
                let Some(comp_file) = validate_file(comp_uid, comp_item.file.as_deref())? else {
                    staged_missing.push(skipped_entry(comp_item, comp_uid));
                    continue;
                };
                if !source_file_exists(comp_file) {
                    staged_missing.push(skipped_entry(comp_item, comp_uid));
                    continue;
                }
                if target_file_exists(comp_file)
                    || planned_files.contains(comp_file)
                    || !seen_comp_files.insert(comp_file.to_owned())
                {
                    staged_conflicts.push(skipped_entry(comp_item, comp_uid));
                    continue;
                }
                let mut cloned_comp = comp_item.clone();
                cloned_comp.file_data = None;
                staged_companions.push((comp_uid.to_owned(), cloned_comp));
                staged_companion_files.push(ProfileFileCopy {
                    source_file: comp_file.into(),
                    target_file: comp_file.into(),
                    replace_existing: false,
                });
            }

            skipped_missing.extend(staged_missing);
            skipped_file_conflict.extend(staged_conflicts);

            let mut cloned_profile = item.clone();
            cloned_profile.file_data = None;
            if let Some(option) = &mut cloned_profile.option {
                drop_unknown_companions(option, |uid| {
                    known_uids.contains(uid) || staged_companions.iter().any(|(staged, _)| staged == uid)
                });
            }
            merged_items.push(cloned_profile);
            known_uids.insert(uid.to_owned());
            planned_files.insert(file.to_owned());
            files_to_copy.push(ProfileFileCopy {
                source_file: file.into(),
                target_file: file.into(),
                replace_existing: false,
            });
            if first_imported_uid.is_none() {
                first_imported_uid = Some(uid.into());
            }
            match item.itype.as_deref() {
                Some("remote") => imported_remote += 1,
                Some("local") => imported_local += 1,
                _ => {}
            }

            for (comp_uid, comp_item) in staged_companions {
                known_uids.insert(comp_uid);
                merged_items.push(comp_item);
            }
            for copy in staged_companion_files {
                planned_files.insert(copy.target_file.as_str().to_owned());
                files_to_copy.push(copy);
            }
        }

        if merged.current.is_none() {
            if let Some(src_current) = source.current.as_ref()
                && merged.get_item(src_current.as_str()).is_ok_and(is_user_profile)
            {
                merged.current = Some(src_current.clone());
            } else if source.current.is_some()
                && let Some(fallback) = first_imported_uid
            {
                merged.current = Some(fallback);
            }
        }

        Ok(ProfileImportPlan {
            merged,
            files_to_copy,
            imported_remote,
            imported_local,
            skipped_existing,
            skipped_missing,
            skipped_file_conflict,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn additive_merge_skips_uid_clash_and_keeps_phoenix_current_and_globals() -> Result<(), Box<dyn std::error::Error>>
    {
        let target: IProfiles = serde_yaml_ng::from_str(
            r"
current: p1
items:
  - {uid: Merge, type: merge, file: Merge.yaml, name: Phoenix Merge}
  - {uid: Script, type: script, file: Script.js, name: Phoenix Script}
  - {uid: p1, type: remote, file: p1.yaml, name: Phoenix Sub}
",
        )?;
        let source: IProfiles = serde_yaml_ng::from_str(
            r"
current: p2
items:
  - {uid: Merge, type: merge, file: Merge.yaml, name: Verge Merge}
  - {uid: Script, type: script, file: Script.js, name: Verge Script}
  - {uid: p1, type: remote, file: p1.yaml, name: Verge Sub}
  - {uid: p2, type: local, file: p2.yaml, name: Verge Local}
",
        )?;

        let plan = target.plan_additive_import(
            &source,
            |_| true,
            |file| matches!(file, "Merge.yaml" | "Script.js" | "p1.yaml"),
        )?;

        assert_eq!(plan.imported_remote, 0);
        assert_eq!(plan.imported_local, 1);
        assert_eq!(plan.skipped_existing, 1);
        assert!(plan.skipped_missing.is_empty());
        assert!(plan.skipped_file_conflict.is_empty());
        assert_eq!(plan.merged.current.as_deref(), Some("p1"));
        assert_eq!(plan.merged.get_item("p1")?.name.as_deref(), Some("Phoenix Sub"));
        assert_eq!(plan.merged.get_item("p2")?.name.as_deref(), Some("Verge Local"));
        assert_eq!(plan.merged.get_item("Merge")?.name.as_deref(), Some("Phoenix Merge"));
        assert_eq!(plan.merged.get_item("Script")?.name.as_deref(), Some("Phoenix Script"));
        assert_eq!(
            plan.files_to_copy,
            vec![ProfileFileCopy {
                source_file: "p2.yaml".into(),
                target_file: "p2.yaml".into(),
                replace_existing: false,
            }]
        );
        Ok(())
    }

    #[test]
    fn empty_phoenix_replaces_global_merge_and_script_and_adopts_source_current()
    -> Result<(), Box<dyn std::error::Error>> {
        let target: IProfiles = serde_yaml_ng::from_str(
            r"
items:
  - {uid: Merge, type: merge, file: Merge.yaml, name: Default Merge}
  - {uid: Script, type: script, file: Script.js, name: Default Script}
",
        )?;
        let source: IProfiles = serde_yaml_ng::from_str(
            r"
current: sub2
items:
  - {uid: Merge, type: merge, file: Merge.yaml, name: Verge Merge}
  - {uid: Script, type: script, file: Script.js, name: Verge Script}
  - {uid: sub1, type: remote, file: sub1.yaml, name: Sub 1}
  - {uid: sub2, type: remote, file: sub2.yaml, name: Sub 2}
",
        )?;

        let plan = target.plan_additive_import(&source, |_| true, |file| matches!(file, "Merge.yaml" | "Script.js"))?;

        assert_eq!(plan.imported_remote, 2);
        assert_eq!(plan.merged.current.as_deref(), Some("sub2"));
        assert_eq!(plan.merged.get_item("Merge")?.name.as_deref(), Some("Verge Merge"));
        assert_eq!(plan.merged.get_item("Script")?.name.as_deref(), Some("Verge Script"));
        assert_eq!(
            plan.files_to_copy,
            vec![
                ProfileFileCopy {
                    source_file: "Merge.yaml".into(),
                    target_file: "Merge.yaml".into(),
                    replace_existing: true,
                },
                ProfileFileCopy {
                    source_file: "Script.js".into(),
                    target_file: "Script.js".into(),
                    replace_existing: true,
                },
                ProfileFileCopy {
                    source_file: "sub1.yaml".into(),
                    target_file: "sub1.yaml".into(),
                    replace_existing: false,
                },
                ProfileFileCopy {
                    source_file: "sub2.yaml".into(),
                    target_file: "sub2.yaml".into(),
                    replace_existing: false,
                },
            ]
        );
        Ok(())
    }

    #[test]
    fn imports_companions_and_skips_missing_files_without_aborting() -> Result<(), Box<dyn std::error::Error>> {
        let target = IProfiles::default();
        let source: IProfiles = serde_yaml_ng::from_str(
            r"
current: missing-prof
items:
  - uid: ok-prof
    type: remote
    file: ok.yaml
    name: Good Sub
    option:
      merge: m1
      script: s1
      rules: r1
      proxies: p1
      groups: g1
  - {uid: m1, type: merge, file: m1.yaml}
  - {uid: s1, type: script, file: s1.js}
  - {uid: r1, type: rules, file: r1.yaml}
  - {uid: p1, type: proxies, file: p1.yaml}
  - {uid: g1, type: groups, file: g1.yaml}
  - uid: missing-prof
    type: local
    file: gone.yaml
    name: Missing Local
    option:
      merge: m2
  - {uid: m2, type: merge, file: m2.yaml}
",
        )?;

        let plan = target.plan_additive_import(&source, |file| file != "gone.yaml" && file != "r1.yaml", |_| false)?;

        assert_eq!(plan.imported_remote, 1);
        assert_eq!(plan.imported_local, 0);
        // Fallback to imported profile because source.current pointed to a missing profile.
        assert_eq!(plan.merged.current.as_deref(), Some("ok-prof"));
        assert!(plan.merged.get_item("ok-prof").is_ok());
        assert!(plan.merged.get_item("m1").is_ok());
        assert!(plan.merged.get_item("s1").is_ok());
        assert!(plan.merged.get_item("p1").is_ok());
        assert!(plan.merged.get_item("g1").is_ok());
        // Missing companion and missing profile (plus its unreferenced companion) are not imported.
        assert!(plan.merged.get_item("r1").is_err());
        assert!(plan.merged.get_item("missing-prof").is_err());
        assert!(plan.merged.get_item("m2").is_err());
        let missing_uids: Vec<_> = plan.skipped_missing.iter().map(|s| s.uid.as_str()).collect();
        assert_eq!(missing_uids, vec!["r1", "missing-prof"]);
        // The profile no longer names the extension that is missing, but keeps the others.
        let option = plan
            .merged
            .items
            .iter()
            .flatten()
            .filter_map(|item| item.option.as_ref())
            .next()
            .ok_or("missing options")?;
        assert!(option.rules.is_none());
        assert!(option.merge.is_some());
        Ok(())
    }

    #[test]
    fn rejects_path_separators_in_profile_and_companion_filenames() -> Result<(), Box<dyn std::error::Error>> {
        let target = IProfiles::default();
        for bad_file in ["../escape.yaml", "sub/a.yaml", r"sub\a.yaml", "..", "."] {
            let source: IProfiles =
                serde_yaml_ng::from_str(&format!("items:\n  - {{uid: bad, type: local, file: '{bad_file}'}}\n"))?;
            assert_eq!(
                target.plan_additive_import(&source, |_| true, |_| false).unwrap_err(),
                ProfileImportError::InvalidFile {
                    uid: "bad".to_owned(),
                    file: bad_file.to_owned(),
                }
            );
        }

        let bad_companion: IProfiles = serde_yaml_ng::from_str(
            r"
items:
  - {uid: ok, type: remote, file: ok.yaml, option: {script: bad_s}}
  - {uid: bad_s, type: script, file: '../evil.js'}
",
        )?;
        assert_eq!(
            target
                .plan_additive_import(&bad_companion, |_| true, |_| false)
                .unwrap_err(),
            ProfileImportError::InvalidFile {
                uid: "bad_s".to_owned(),
                file: "../evil.js".to_owned(),
            }
        );
        Ok(())
    }

    #[test]
    fn never_overwrites_existing_phoenix_profile_file_on_different_uid() -> Result<(), Box<dyn std::error::Error>> {
        let target = IProfiles::default();
        let source: IProfiles = serde_yaml_ng::from_str(
            r"
items:
  - {uid: new-uid, type: local, file: existing.yaml, name: Colliding}
",
        )?;
        let plan = target.plan_additive_import(&source, |_| true, |file| file == "existing.yaml")?;
        assert_eq!(plan.imported_local, 0);
        assert!(plan.files_to_copy.is_empty());
        assert_eq!(plan.skipped_file_conflict.len(), 1);
        assert_eq!(plan.skipped_file_conflict[0].uid.as_str(), "new-uid");
        Ok(())
    }
}
