use crate::config::{IProfiles, IVerge, NetworkAction, NetworkPause, NetworkRule};

#[derive(Default)]
pub(super) struct Last {
    pub names: Vec<String>,
    pub rules: Vec<NetworkRule>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Profile<'a> {
    Keep,
    Missing,
    Switch(&'a str),
}

pub(super) struct Decision<'a> {
    pub network: &'a str,
    pub switches: Option<IVerge>,
    pub profile: Profile<'a>,
}

fn matching<'a>(rules: &'a [NetworkRule], names: &[String]) -> Option<&'a NetworkRule> {
    rules
        .iter()
        .find(|rule| rule.network != "*" && names.contains(&rule.network))
        .or_else(|| rules.iter().find(|rule| rule.network == "*"))
}

pub(super) fn restore(config: &IVerge) -> Option<IVerge> {
    let paused = config.network_paused?;
    Some(IVerge {
        enable_tun_mode: (paused.tun && !config.enable_tun_mode.unwrap_or_default()).then_some(true),
        enable_system_proxy: (paused.system_proxy && !config.enable_system_proxy.unwrap_or_default()).then_some(true),
        network_paused: Some(NetworkPause::default()),
        ..IVerge::default()
    })
}

fn pause(config: &IVerge) -> Option<IVerge> {
    let system_proxy = config.enable_system_proxy.unwrap_or_default();
    let tun = config.enable_tun_mode.unwrap_or_default();
    let prior = config.network_paused.unwrap_or_default();
    (system_proxy || tun).then(|| IVerge {
        enable_tun_mode: tun.then_some(false),
        enable_system_proxy: system_proxy.then_some(false),
        network_paused: Some(NetworkPause {
            system_proxy: system_proxy || prior.system_proxy,
            tun: tun || prior.tun,
        }),
        ..IVerge::default()
    })
}

/// Names are sorted and deduplicated at the platform boundary. Offline never consumes an edit.
pub(super) fn decide<'a>(
    last: &Last,
    names: &'a [String],
    config: &'a IVerge,
    profiles: &IProfiles,
) -> Option<Decision<'a>> {
    let first = names.first()?;
    let rules = config.network_rules.as_deref().unwrap_or_default();
    if last.names == names && last.rules == rules {
        return None;
    }
    let rule = matching(rules, names);
    let action = rule.map(|r| &r.action);
    let network = rule.filter(|r| r.network != "*").map_or(first, |r| &r.network);
    let profile = match action {
        Some(NetworkAction::Profile { uid }) if !super::profiles(profiles).any(|(id, _)| id == uid) => Profile::Missing,
        Some(NetworkAction::Profile { uid }) if profiles.current.as_deref() != Some(uid.as_str()) => {
            Profile::Switch(uid)
        }
        _ => Profile::Keep,
    };
    let switches = if matches!(action, Some(NetworkAction::Pause)) {
        // An edit to another rule must not undo a manual override on the same connection.
        let still_paused = last.names == names
            && matching(&last.rules, names).is_some_and(|r| matches!(r.action, NetworkAction::Pause));
        if still_paused || (last.names.is_empty() && config.network_paused.is_some()) {
            None
        } else {
            pause(config)
        }
    } else {
        restore(config)
    };
    Some(Decision {
        network,
        switches,
        profile,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> IVerge {
        serde_yaml_ng::from_str(
            "
enable_tun_mode: true
enable_system_proxy: true
network_rules:
- {network: '*', action: profile, uid: fallback}
- {network: Home, action: pause}
- {network: Office, action: profile, uid: work}
- {network: Lab, action: profile, uid: deleted}
",
        )
        .unwrap()
    }

    #[test]
    fn order_fallback_deleted_current_and_unchanged() {
        let profiles = serde_yaml_ng::from_str(
            "current: fallback
items:
- {uid: fallback, type: local}
- {uid: work, type: remote}",
        )
        .unwrap();
        let config = settings();
        let home = ["Home".into(), "Office".into()];
        let last = Last::default();
        let decision = decide(&last, &home, &config, &profiles).unwrap();
        assert_eq!(decision.network, "Home");
        assert_eq!(decision.profile, Profile::Keep);
        assert!(decision.switches.is_some());
        for (network, profile) in [
            ("Office", Profile::Switch("work")),
            ("Lab", Profile::Missing),
            ("Other", Profile::Keep),
        ] {
            assert_eq!(
                decide(&last, &[network.into()], &config, &profiles).unwrap().profile,
                profile
            );
        }
        let last = Last {
            names: home.to_vec(),
            rules: config.network_rules.clone().unwrap(),
        };
        assert!(decide(&last, &home, &config, &profiles).is_none());
        let mut edited = config;
        edited.network_rules.as_mut().unwrap().remove(1);
        assert_eq!(
            decide(&last, &home, &edited, &profiles).unwrap().profile,
            Profile::Switch("work")
        );
    }

    #[test]
    fn fallback_restores_before_switching_and_resume_waits_for_a_network_change() {
        let profiles = serde_yaml_ng::from_str("items: [{uid: fallback, type: local}]").unwrap();
        let mut config = settings();
        let home = Last {
            names: vec!["Home".into()],
            rules: config.network_rules.clone().unwrap(),
        };
        config.patch_config(&pause(&config).unwrap());
        let away = ["Other".into()];
        let plan = decide(&home, &away, &config, &profiles).unwrap();
        assert_eq!(plan.network, "Other");
        assert_eq!(plan.profile, Profile::Switch("fallback"));
        let patch = plan.switches.unwrap();
        assert_eq!(
            (patch.enable_system_proxy, patch.enable_tun_mode),
            (Some(true), Some(true))
        );

        config.patch_config(&restore(&config).unwrap());
        assert!(config.network_paused.is_none());
        assert!(decide(&home, &home.names, &config, &profiles).is_none());
        let changed = ["Home".into(), "Wired".into()];
        let next = decide(&home, &changed, &config, &profiles).unwrap().switches.unwrap();
        assert_eq!(
            (next.enable_system_proxy, next.enable_tun_mode),
            (Some(false), Some(false))
        );
    }

    #[test]
    fn pause_manual_override_and_restore_after_restart() {
        let mut config = settings();
        let home = ["Home".into()];
        let profiles = IProfiles::default();
        let patch = decide(&Last::default(), &home, &config, &profiles)
            .unwrap()
            .switches
            .unwrap();
        config.patch_config(&patch);
        assert_eq!(config.enable_system_proxy, Some(false));
        assert_eq!(config.enable_tun_mode, Some(false));
        config.patch_config(&IVerge {
            enable_tun_mode: Some(true),
            ..IVerge::default()
        });
        assert_eq!(
            config.network_paused,
            Some(NetworkPause {
                system_proxy: true,
                tun: false
            })
        );
        let last = Last {
            names: home.to_vec(),
            rules: config.network_rules.clone().unwrap(),
        };
        config.network_rules.as_mut().unwrap().remove(0);
        assert!(decide(&last, &home, &config, &profiles).unwrap().switches.is_none());
        let mut config: IVerge = serde_yaml_ng::from_str(&serde_yaml_ng::to_string(&config).unwrap()).unwrap();
        assert!(decide(&Last::default(), &[], &config, &profiles).is_none());
        assert!(
            decide(&Last::default(), &home, &config, &profiles)
                .unwrap()
                .switches
                .is_none()
        );
        let patch = decide(&Last::default(), &["Elsewhere".into()], &config, &profiles)
            .unwrap()
            .switches
            .unwrap();
        assert_eq!(patch.enable_system_proxy, Some(true));
        assert_eq!(patch.enable_tun_mode, None);
        config.patch_config(&patch);
        assert_eq!(config.network_paused, None);
    }

    #[test]
    fn only_owned_switches_are_restored_even_when_the_last_rule_is_removed() {
        let mut config = settings();
        config.enable_system_proxy = Some(false);
        config.patch_config(&pause(&config).unwrap());
        config.network_rules = None;
        let patch = decide(&Last::default(), &["Home".into()], &config, &IProfiles::default())
            .unwrap()
            .switches
            .unwrap();
        assert_eq!(patch.enable_tun_mode, Some(true));
        assert_eq!(patch.enable_system_proxy, None);
    }

    #[test]
    fn bad_entry_does_not_discard_other_settings() {
        let config: IVerge = serde_yaml_ng::from_str(
            "
language: en
network_paused: invalid
network_rules:
- {network: Home, action: pause}
- {network: Broken, action: profile}
- {network: Other, action: unknown}
- {network: Office, action: profile, uid: work}
",
        )
        .unwrap();
        let saved: IVerge = serde_yaml_ng::from_str(&serde_yaml_ng::to_string(&config).unwrap()).unwrap();
        assert_eq!(saved.language.as_deref(), Some("en"));
        assert_eq!(saved.network_paused, None);
        assert_eq!(saved.network_rules, config.network_rules);
        assert_eq!(saved.network_rules.unwrap().len(), 2);
    }
}
