use criterion::{Criterion, criterion_group, criterion_main};
use phoenix_profile_script::execute;
use serde_json::json;
use std::hint::black_box;
use tokio::runtime::Runtime;

fn bench_script(c: &mut Criterion) {
    #[allow(clippy::panic, reason = "bench setup cannot proceed without a runtime")]
    let rt = Runtime::new().unwrap_or_else(|e| panic!("Tokio runtime init failed: {e}"));

    let identity_script = "function main(config, profileName) { return config; }";
    let prepend_script = r#"
function main(config, profileName) {
  if (!Array.isArray(config.rules)) config.rules = [];
  for (let i = 0; i < 50; i++) {
    config.rules.unshift("DOMAIN-SUFFIX,bench-" + i + ".example.com,DIRECT");
  }
  return config;
}
"#;
    let config = json!({
        "proxies": (0..100).map(|i| json!({"name": format!("n-{i}"), "type": "ss"})).collect::<Vec<_>>(),
        "rules": (0..200).map(|i| format!("DOMAIN-SUFFIX,r-{i}.example.com,PROXY")).collect::<Vec<_>>(),
    });

    let mut group = c.benchmark_group("profile_script");
    group.sample_size(20);
    group.warm_up_time(std::time::Duration::from_millis(300));
    group.measurement_time(std::time::Duration::from_secs(2));

    group.bench_function("identity_100p_200r", |b| {
        b.to_async(&rt).iter(|| async {
            let (res, _) = execute(identity_script.into(), black_box(config.clone()), "bench".into()).await;
            black_box(res.ok().map(|m| m.len()));
        });
    });

    group.bench_function("prepend_50_rules", |b| {
        b.to_async(&rt).iter(|| async {
            let (res, _) = execute(prepend_script.into(), black_box(config.clone()), "bench".into()).await;
            black_box(res.ok().map(|m| m.len()));
        });
    });

    group.finish();
}

criterion_group!(benches, bench_script);
criterion_main!(benches);
