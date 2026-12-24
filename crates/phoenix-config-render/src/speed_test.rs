use serde_yaml_ng::{Mapping, Sequence, Value};

/// Names both the listener and the hidden group it sends everything through.
pub const SPEED_TEST_GROUP: &str = "phoenix-speed-test";

/// The hidden group with the nodes of one provider. The core selects by name, so nodes that
/// share one can only be told apart by the group they are selected in.
pub fn speed_test_provider_group(provider: &str) -> String {
    format!("{SPEED_TEST_GROUP}: {provider}")
}

/// A loopback listener that lets the app download through one node, whatever the rules and
/// selections say. The credentials keep other programs from using it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpeedTestListener {
    pub port: u16,
    pub username: String,
    pub password: String,
}

fn has_name(config: &Mapping, key: &str) -> bool {
    config
        .get(key)
        .and_then(Value::as_sequence)
        .into_iter()
        .flatten()
        .filter_map(|item| item.get("name")?.as_str())
        .any(|name| name.starts_with(SPEED_TEST_GROUP))
}

fn push(config: &mut Mapping, key: &str, item: Mapping) {
    if let Some(Value::Sequence(items)) = config.get_mut(key) {
        items.push(item.into());
    } else {
        config.insert(key.into(), Sequence::from([item.into()]).into());
    }
}

/// Runs after every override. A profile that already uses such a name keeps it, without a speed
/// test.
pub(crate) fn add_speed_test(config: &mut Mapping, listener: &SpeedTestListener) {
    if ["proxies", "proxy-groups", "listeners"]
        .iter()
        .any(|key| has_name(config, key))
    {
        return;
    }
    let mapping = |pairs: Vec<(&str, Value)>| -> Mapping {
        pairs
            .into_iter()
            .map(|(key, value)| (Value::from(key), value))
            .collect()
    };
    let user = mapping(vec![
        ("username", listener.username.as_str().into()),
        ("password", listener.password.as_str().into()),
    ]);
    let providers: Vec<String> = config
        .get("proxy-providers")
        .and_then(Value::as_mapping)
        .into_iter()
        .flat_map(Mapping::keys)
        .filter_map(|name| name.as_str().map(str::to_owned))
        .collect();
    // The core rejects a group that ends up with no member at all.
    let mut members = Sequence::from(["DIRECT".into()]);
    for provider in providers {
        let name = speed_test_provider_group(&provider);
        members.push(name.as_str().into());
        push(
            config,
            "proxy-groups",
            mapping(vec![
                ("name", name.into()),
                ("type", "select".into()),
                ("hidden", true.into()),
                ("use", Sequence::from([provider.into()]).into()),
            ]),
        );
    }
    push(
        config,
        "proxy-groups",
        mapping(vec![
            ("name", SPEED_TEST_GROUP.into()),
            ("type", "select".into()),
            ("hidden", true.into()),
            ("include-all-proxies", true.into()),
            ("proxies", members.into()),
        ]),
    );
    push(
        config,
        "listeners",
        mapping(vec![
            ("name", SPEED_TEST_GROUP.into()),
            ("type", "mixed".into()),
            ("listen", "127.0.0.1".into()),
            ("port", listener.port.into()),
            ("proxy", SPEED_TEST_GROUP.into()),
            ("users", Sequence::from([user.into()]).into()),
        ]),
    );
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "tests assert by panicking")]
mod tests {
    use super::*;

    fn listener() -> SpeedTestListener {
        SpeedTestListener {
            port: 4567,
            username: "user".to_owned(),
            password: "secret".to_owned(),
        }
    }

    #[test]
    fn adds_a_hidden_group_and_a_protected_loopback_listener() {
        let mut config: Mapping = serde_yaml_ng::from_str(
            "{proxies: [{name: A}], proxy-groups: [{name: Pick, type: select, proxies: [A]}], listeners: null}",
        )
        .unwrap();
        add_speed_test(&mut config, &listener());

        let groups = config["proxy-groups"].as_sequence().unwrap();
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[1]["name"].as_str(), Some(SPEED_TEST_GROUP));
        assert_eq!(groups[1]["hidden"].as_bool(), Some(true));
        let listeners = config["listeners"].as_sequence().unwrap();
        assert_eq!(listeners.len(), 1);
        assert_eq!(listeners[0]["listen"].as_str(), Some("127.0.0.1"));
        assert_eq!(listeners[0]["port"].as_u64(), Some(4567));
        assert_eq!(listeners[0]["proxy"].as_str(), Some(SPEED_TEST_GROUP));
        assert_eq!(listeners[0]["users"][0]["password"].as_str(), Some("secret"));
    }

    #[test]
    fn nodes_of_each_provider_get_a_group_of_their_own() {
        let mut config: Mapping =
            serde_yaml_ng::from_str("{proxies: [{name: Same}], proxy-providers: {a: {}, b: {}}}").unwrap();
        add_speed_test(&mut config, &listener());

        let expected: Value = serde_yaml_ng::from_str(
            "- {name: 'phoenix-speed-test: a', type: select, hidden: true, use: [a]}\n\
             - {name: 'phoenix-speed-test: b', type: select, hidden: true, use: [b]}\n\
             - {name: phoenix-speed-test, type: select, hidden: true, include-all-proxies: true,\n\
             \x20  proxies: [DIRECT, 'phoenix-speed-test: a', 'phoenix-speed-test: b']}",
        )
        .unwrap();
        assert_eq!(config["proxy-groups"], expected);
    }

    #[test]
    fn leaves_a_profile_that_uses_the_name_alone() {
        for key in ["proxies", "proxy-groups", "listeners"] {
            for name in [SPEED_TEST_GROUP.to_owned(), speed_test_provider_group("a")] {
                let mut config: Mapping = serde_yaml_ng::from_str(&format!(
                    "{{proxy-providers: {{a: {{}}}}, {key}: [{{name: '{name}', type: x}}]}}"
                ))
                .unwrap();
                let before = config.clone();
                add_speed_test(&mut config, &listener());
                assert_eq!(config, before);
            }
        }
    }
}
