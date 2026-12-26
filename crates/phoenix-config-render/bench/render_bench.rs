use criterion::{Criterion, criterion_group, criterion_main};
use phoenix_config_render::{ChainItem, ChainType, RenderChain, RenderProfile, RenderSettings, SeqMap, render};
use serde_yaml_ng::{Mapping, Sequence, Value};
use std::hint::black_box;
use std::sync::Arc;
use tokio::runtime::Runtime;

fn make_profile(proxy_count: usize, rule_count: usize, delete_count: usize) -> RenderProfile {
    let mut config = Mapping::new();
    let mut proxies = Sequence::with_capacity(proxy_count);
    let mut member_names = Sequence::with_capacity(proxy_count);
    for i in 0..proxy_count {
        let name = format!("node-{i:04}");
        let mut proxy = Mapping::new();
        proxy.insert(Value::from("name"), Value::from(name.as_str()));
        proxy.insert(Value::from("type"), Value::from("ss"));
        proxy.insert(Value::from("server"), Value::from("127.0.0.1"));
        proxy.insert(Value::from("port"), Value::from(8388));
        proxy.insert(Value::from("cipher"), Value::from("aes-128-gcm"));
        proxy.insert(Value::from("password"), Value::from("secret"));
        proxies.push(Value::Mapping(proxy));
        member_names.push(Value::String(name));
    }
    config.insert(Value::from("proxies"), Value::Sequence(proxies));

    let mut group = Mapping::new();
    group.insert(Value::from("name"), Value::from("PROXY"));
    group.insert(Value::from("type"), Value::from("select"));
    group.insert(Value::from("proxies"), Value::Sequence(member_names));
    config.insert(
        Value::from("proxy-groups"),
        Value::Sequence(vec![Value::Mapping(group)]),
    );

    let mut rules = Sequence::with_capacity(rule_count);
    for i in 0..rule_count {
        rules.push(Value::String(format!("DOMAIN-SUFFIX,host-{i}.example.com,PROXY")));
    }
    config.insert(Value::from("rules"), Value::Sequence(rules));

    let delete: Vec<String> = (0..delete_count).map(|i| format!("node-{i:04}")).collect();
    let proxies_item = Arc::new(ChainItem {
        uid: "p".into(),
        data: ChainType::Proxies(SeqMap {
            delete,
            ..SeqMap::default()
        }),
    });

    RenderProfile::new(
        config,
        "bench".into(),
        RenderChain {
            proxies_item: Some(proxies_item),
            ..RenderChain::default()
        },
    )
}

fn make_settings() -> RenderSettings {
    RenderSettings {
        clash_config: Mapping::new(),
        enable_tun: false,
        enable_builtin: false,
        enable_traffic_history: false,
        socks_enabled: true,
        http_enabled: true,
        enable_external_controller: false,
        speed_test: None,
        direct_apps: Vec::new(),
        ad_block: Default::default(),
        #[cfg(not(target_os = "windows"))]
        redir_enabled: false,
        #[cfg(target_os = "linux")]
        tproxy_enabled: false,
    }
}

fn bench_render(c: &mut Criterion) {
    #[allow(clippy::panic, reason = "bench setup cannot proceed without a runtime")]
    let rt = Runtime::new().unwrap_or_else(|e| panic!("Tokio runtime init failed: {e}"));

    let mut group = c.benchmark_group("config_render");
    group.sample_size(20);
    group.warm_up_time(std::time::Duration::from_millis(300));
    group.measurement_time(std::time::Duration::from_secs(2));

    let base_profile = make_profile(1_000, 10_000, 500);
    let base_config = base_profile.config.clone();
    let proxies_item = Arc::clone(&base_profile.proxies_item);

    group.bench_function("render_1k_proxies_10k_rules_500_del", |b| {
        b.to_async(&rt).iter(|| {
            let profile = RenderProfile::new(
                base_config.clone(),
                "bench".into(),
                RenderChain {
                    proxies_item: Some(Arc::clone(&proxies_item)),
                    ..RenderChain::default()
                },
            );
            let settings = make_settings();
            async move {
                let out = render(profile, settings, None, |_, _, _| async {
                    (Ok(Mapping::new()), vec![])
                })
                .await;
                black_box(out.config.len());
            }
        });
    });

    group.finish();
}

criterion_group!(benches, bench_render);
criterion_main!(benches);
