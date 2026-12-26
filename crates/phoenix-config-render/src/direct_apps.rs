//! Programs that always connect directly, ahead of whatever the profile routes.

use serde_yaml_ng::{Mapping, Value};
use std::collections::HashSet;

/// The rule that sends `entry`, a program name or full path, direct. `None` when Mihomo,
/// which splits rules at commas, cannot express it.
pub fn direct_app_rule(entry: &str) -> Option<String> {
    let name = entry.trim();
    if name.is_empty() || entry.contains([',', '\n', '\r']) {
        return None;
    }
    let kind = if name.contains(['/', '\\']) {
        "PROCESS-PATH"
    } else {
        "PROCESS-NAME"
    };
    Some(format!("{kind},{name},DIRECT"))
}

pub(crate) fn use_direct_apps(mut config: Mapping, apps: &[String]) -> Mapping {
    let mut added = HashSet::new();
    let mut rules: Vec<Value> = apps
        .iter()
        .filter_map(|entry| direct_app_rule(entry))
        .filter(|rule| added.insert(rule.clone()))
        .map(Value::from)
        .collect();
    if rules.is_empty() {
        return config;
    }
    match config.get_mut("rules") {
        Some(Value::Sequence(existing)) => {
            existing.retain(|rule| !rule.as_str().is_some_and(|rule| added.contains(rule)));
            rules.append(existing);
            *existing = rules;
        }
        None | Some(Value::Null) => {
            config.insert("rules".into(), rules.into());
        }
        // The core rejects any other shape; replacing it would hide that.
        Some(_) => return config,
    }
    // These rules need to know which program opened a connection.
    if crate::process_lookup_disabled(&config) {
        config.insert("find-process-mode".into(), "strict".into());
    }
    config
}

#[cfg(test)]
#[allow(clippy::expect_used, reason = "tests assert by panicking")]
mod tests {
    use super::{Mapping, direct_app_rule, use_direct_apps};
    use crate::{ChainItem, ChainType, RenderChain, RenderProfile, RenderSettings, ScriptOutcome, mihomo_yaml};
    use std::future::ready;
    use std::sync::Arc;

    fn mapping(yaml: &str) -> Mapping {
        serde_yaml_ng::from_str(yaml).expect("test config should be valid")
    }

    fn apps(entries: &[&str]) -> Vec<String> {
        entries.iter().map(|&entry| entry.to_owned()).collect()
    }

    #[test]
    fn a_name_matches_any_copy_and_a_path_one_file() {
        assert_eq!(
            direct_app_rule(" game.exe ").as_deref(),
            Some("PROCESS-NAME,game.exe,DIRECT")
        );
        for path in [r"D:\My Games\游戏 (x86)\game.exe", "/opt/games/game"] {
            assert_eq!(direct_app_rule(path), Some(format!("PROCESS-PATH,{path},DIRECT")));
        }
        for rejected in ["", "   ", "a,b.exe", "game.exe\n", "a\r\nb.exe"] {
            assert_eq!(direct_app_rule(rejected), None, "{rejected:?}");
        }
    }

    #[test]
    fn rules_lead_in_list_order_without_duplicates() {
        let config = mapping("rules: ['DOMAIN,a.example,PROXY', 'PROCESS-NAME,b.exe,DIRECT', 'MATCH,PROXY']");

        let result = use_direct_apps(config, &apps(&["a.exe", "bad,name", "b.exe", "a.exe"]));

        assert_eq!(
            result,
            mapping(
                "rules: ['PROCESS-NAME,a.exe,DIRECT', 'PROCESS-NAME,b.exe,DIRECT', 'DOMAIN,a.example,PROXY', 'MATCH,PROXY']"
            )
        );
        assert_eq!(
            use_direct_apps(Mapping::new(), &apps(&["a.exe"])),
            mapping("rules: ['PROCESS-NAME,a.exe,DIRECT']")
        );
    }

    #[test]
    fn process_lookup_is_only_switched_on_when_off_and_needed() {
        let mode = |yaml: &str, entries: &[&str]| {
            use_direct_apps(mapping(yaml), &apps(entries))
                .get("find-process-mode")
                .and_then(|value| value.as_str())
                .map(str::to_owned)
        };
        assert_eq!(mode("find-process-mode: off", &["a.exe"]).as_deref(), Some("strict"));
        assert_eq!(mode("find-process-mode: always", &["a.exe"]).as_deref(), Some("always"));
        assert_eq!(mode("mode: rule", &["a.exe"]), None);
        assert_eq!(mode("find-process-mode: off", &["  "]).as_deref(), Some("off"));
    }

    async fn render(entries: &[&str]) -> Mapping {
        let item = |data| Some(Arc::new(ChainItem { uid: "".into(), data }));
        let profile = RenderProfile::new(
            mapping("find-process-mode: off\nrules: ['MATCH,PROXY']"),
            "demo".into(),
            RenderChain {
                global_merge: item(ChainType::Merge(mapping("rules: ['DOMAIN,merge.example,PROXY']"))),
                script_item: item(ChainType::Script("script".into())),
                ..Default::default()
            },
        );
        let settings = RenderSettings {
            clash_config: Mapping::new(),
            enable_tun: false,
            enable_builtin: false,
            socks_enabled: false,
            http_enabled: false,
            enable_external_controller: false,
            enable_traffic_history: false,
            speed_test: None,
            direct_apps: apps(entries),
            ad_block: Default::default(),
            #[cfg(not(target_os = "windows"))]
            redir_enabled: false,
            #[cfg(target_os = "linux")]
            tproxy_enabled: false,
        };
        // Stands in for a user script that puts its own rule first.
        let script = |_, input, _| {
            let mut config: Mapping = serde_json::from_value(input).expect("script input should be a mapping");
            if let Some(rules) = config.get_mut("rules").and_then(|rules| rules.as_sequence_mut()) {
                rules.insert(0, "DOMAIN,script.example,PROXY".into());
            }
            ready::<ScriptOutcome>((Ok(config), Vec::new()))
        };
        crate::render(profile, settings, None, script).await.config
    }

    #[tokio::test]
    async fn rules_precede_merge_and_script_rules_and_an_empty_list_changes_nothing() {
        let yaml = |config: &Mapping| mihomo_yaml::serialize(config).expect("yaml");
        let plain = render(&[]).await;
        assert_eq!(yaml(&render(&["a,b", " "]).await), yaml(&plain));

        let listed = render(&["a.exe"]).await;
        assert_eq!(
            listed["rules"],
            serde_yaml_ng::Value::from(vec![
                "PROCESS-NAME,a.exe,DIRECT",
                "DOMAIN,script.example,PROXY",
                "DOMAIN,merge.example,PROXY",
            ])
        );
        assert_eq!(listed["find-process-mode"], "strict");
        assert_eq!(plain["find-process-mode"], "off");
    }
}
