use criterion::{Criterion, criterion_group, criterion_main};
use phoenix_mihomo::models::{Connections, Proxies, TrafficConnectionFrame};
use std::fmt::Write as _;
use std::hint::black_box;

fn make_connections_json(count: usize) -> String {
    let mut out = String::with_capacity(count * 380);
    out.push_str(r#"{"downloadTotal":123456789,"uploadTotal":987654321,"memory":45000000,"connections":["#);
    for i in 0..count {
        if i > 0 {
            out.push(',');
        }
        let _ = write!(
            out,
            r#"{{"id":"conn-{i:04}","metadata":{{"network":"tcp","type":"HTTPS","sourceIP":"192.168.1.10","destinationIP":"1.1.1.1","sourcePort":"{}","destinationPort":"443","inboundIP":"127.0.0.1","inboundPort":"7897","inboundName":"mixed","inboundUser":"","host":"host-{i}.example.com","dnsMode":"fake-ip","uid":0,"process":"app.exe","processPath":"C:\\app.exe","specialProxy":"","specialRules":"","remoteDestination":"1.1.1.1","dscp":0,"sniffHost":""}},"upload":1024,"download":4096,"start":"2026-12-25T00:00:00Z","chains":["node-{i}","PROXY"],"rule":"DomainSuffix","rulePayload":"example.com"}}"#,
            40000 + (i % 1000)
        );
    }
    out.push_str("]}");
    out
}

fn make_proxies_json(count: usize) -> String {
    let mut out = String::with_capacity(count * 260);
    out.push_str(r#"{"proxies":{"PROXY":{"alive":true,"all":["#);
    for i in 0..count {
        if i > 0 {
            out.push(',');
        }
        let _ = write!(out, r#""node-{i:04}""#);
    }
    out.push_str(r#"],"history":[],"name":"PROXY","now":"node-0000","type":"Selector","udp":true}"#);
    for i in 0..count {
        let _ = write!(
            out,
            r#","node-{i:04}":{{"alive":true,"history":[{{"time":"2026-12-25T00:00:00Z","delay":{}}}],"name":"node-{i:04}","type":"Shadowsocks","udp":true}}"#,
            20 + (i % 200)
        );
    }
    out.push_str("}}");
    out
}

fn bench_decode(c: &mut Criterion) {
    let connections_json = make_connections_json(1_000);
    let proxies_json = make_proxies_json(2_000);

    let mut group = c.benchmark_group("mihomo_decode");
    group.sample_size(30);
    group.warm_up_time(std::time::Duration::from_millis(300));
    group.measurement_time(std::time::Duration::from_secs(2));

    group.bench_function("connections_1k", |b| {
        b.iter(|| {
            let decoded: Result<Connections, _> = serde_json::from_str(black_box(&connections_json));
            black_box(decoded.ok().and_then(|c| c.connections.map(|v| v.len())));
        });
    });

    group.bench_function("traffic_frame_1k", |b| {
        b.iter(|| {
            let decoded: Result<TrafficConnectionFrame, _> = serde_json::from_str(black_box(&connections_json));
            black_box(decoded.ok().and_then(|frame| frame.connections.map(|v| v.len())));
        });
    });

    group.bench_function("proxies_2k", |b| {
        b.iter(|| {
            let decoded: Result<Proxies, _> = serde_json::from_str(black_box(&proxies_json));
            black_box(decoded.ok().map(|p| p.proxies.len()));
        });
    });

    group.finish();
}

criterion_group!(benches, bench_decode);
criterion_main!(benches);
