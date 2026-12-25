use criterion::{BatchSize, Criterion, criterion_group, criterion_main};
use std::hint::black_box;
use tokio::runtime::Runtime;

use phoenix_task::draft::{Draft, DraftConflict};

#[derive(Default, Clone, Debug)]
struct IVerge {
    enable_auto_launch: Option<bool>,
    enable_tun_mode: Option<bool>,
}

fn make_draft() -> Draft<IVerge> {
    let verge = IVerge {
        enable_auto_launch: Some(true),
        enable_tun_mode: Some(false),
    };
    Draft::new(verge)
}

/// About the size of a generated runtime configuration with 10,000 rules.
fn make_rules(seed: usize) -> Vec<String> {
    (0..10_000)
        .map(|index| format!("DOMAIN-SUFFIX,host-{seed}-{index}.example.com,PROXY"))
        .collect()
}

/// Overwrites the whole value both ways. The replacement is built outside the measurement.
fn bench_overwrite(c: &mut Criterion) {
    let mut group = c.benchmark_group("draft_overwrite_10k_rules");
    group.sample_size(30);
    group.warm_up_time(std::time::Duration::from_millis(300));
    group.measurement_time(std::time::Duration::from_secs(2));

    let draft = Draft::new(make_rules(0));
    let replacement = make_rules(1);
    group.bench_function("edit_draft", |b| {
        b.iter_batched(
            || replacement.clone(),
            |rules| {
                draft.edit_draft(|current| *current = rules);
                draft.discard();
            },
            BatchSize::LargeInput,
        );
    });
    group.bench_function("replace_draft", |b| {
        b.iter_batched(
            || replacement.clone(),
            |rules| {
                draft.replace_draft(rules);
                draft.discard();
            },
            BatchSize::LargeInput,
        );
    });
    group.finish();
}

pub fn bench_draft(c: &mut Criterion) {
    #[allow(clippy::panic, reason = "bench setup cannot proceed without a runtime")]
    let rt = Runtime::new().unwrap_or_else(|e| panic!("Tokio runtime init failed: {e}"));

    let mut group = c.benchmark_group("draft");
    group.sample_size(100);
    group.warm_up_time(std::time::Duration::from_millis(300));
    group.measurement_time(std::time::Duration::from_secs(1));

    group.bench_function("data_mut", |b| {
        b.iter(|| {
            let draft = black_box(make_draft());
            draft.edit_draft(|d| d.enable_tun_mode = Some(true));
            black_box(&draft.latest_arc().enable_tun_mode);
        });
    });

    group.bench_function("draft_mut_first", |b| {
        b.iter(|| {
            let draft = black_box(make_draft());
            draft.edit_draft(|d| d.enable_auto_launch = Some(false));
            let latest = draft.latest_arc();
            black_box(&latest.enable_auto_launch);
        });
    });

    group.bench_function("draft_mut_existing", |b| {
        b.iter(|| {
            let draft = black_box(make_draft());
            {
                draft.edit_draft(|d| {
                    d.enable_tun_mode = Some(true);
                });
                let latest1 = draft.latest_arc();
                black_box(&latest1.enable_tun_mode);
            }
            draft.edit_draft(|d| {
                d.enable_tun_mode = Some(false);
            });
            let latest2 = draft.latest_arc();
            black_box(&latest2.enable_tun_mode);
        });
    });

    group.bench_function("latest_arc", |b| {
        b.iter(|| {
            let draft = black_box(make_draft());
            let latest = draft.latest_arc();
            black_box(&latest.enable_auto_launch);
        });
    });

    group.bench_function("apply", |b| {
        b.iter(|| {
            let draft = black_box(make_draft());
            {
                draft.edit_draft(|d| {
                    d.enable_auto_launch = Some(false);
                });
            }
            draft.apply();
            black_box(&draft);
        });
    });

    group.bench_function("discard", |b| {
        b.iter(|| {
            let draft = black_box(make_draft());
            {
                draft.edit_draft(|d| {
                    d.enable_auto_launch = Some(false);
                });
            }
            draft.discard();
            black_box(&draft);
        });
    });

    group.bench_function("with_data_modify_async", |b| {
        b.to_async(&rt).iter(|| async {
            let draft = black_box(make_draft());
            let _: Result<(), DraftConflict> = draft
                .with_data_modify(|mut box_data| async move {
                    box_data.enable_auto_launch = Some(!box_data.enable_auto_launch.unwrap_or(false));
                    Ok((box_data, ()))
                })
                .await;
        });
    });

    group.finish();
}

criterion_group!(benches, bench_draft, bench_overwrite);
criterion_main!(benches);
