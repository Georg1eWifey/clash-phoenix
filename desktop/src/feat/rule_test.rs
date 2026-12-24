use super::mixed_listener;
use crate::core::handle::Handle;
use anyhow::{Context as _, Result, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use phoenix_mihomo::models::{ClashMode, Log, Network};
use std::{
    net::{IpAddr, SocketAddr},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt as _, AsyncWriteExt as _},
    net::TcpStream,
    time::timeout,
};
use url::Url;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Decision {
    Matched { kind: String, payload: String },
    NoMatch,
    Bypass,
}

#[derive(Debug)]
pub(crate) struct Answer {
    pub decision: Decision,
    pub policy: String,
    pub node: Option<String>,
    pub failed: bool,
}

fn destination(input: &str) -> Option<String> {
    let input = input.trim();
    if input.is_empty() || input.chars().any(char::is_control) {
        return None;
    }
    if let Ok(ip) = input.parse::<IpAddr>() {
        return Some(SocketAddr::new(ip, 443).to_string());
    }
    let url = if input.contains("://") {
        Url::parse(input)
    } else {
        Url::parse(&format!("https://{input}"))
    }
    .ok()?;
    if !matches!(url.scheme(), "http" | "https") || !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    let port = url.port_or_known_default()?;
    (port != 0).then_some(format!("{}:{port}", url.host_str()?))
}

fn matched(kind: &str, payload: &str) -> Decision {
    Decision::Matched {
        kind: kind.into(),
        payload: payload.into(),
    }
}

// Mihomo does not escape brackets in names. Use the live policy names to identify
// the boundary, leaving the entire node name (including any inner brackets) intact.
fn parse_log(line: &str, source: SocketAddr, mode: &ClashMode, known: &impl Fn(&str) -> bool) -> Option<Answer> {
    let (left, right) = line.strip_prefix("[TCP] ")?.split_once(" --> ")?;
    let source = source.to_string();
    let (prefix, suffix) = left.rsplit_once(&source)?;
    if !(suffix.is_empty() || suffix.starts_with('(') && suffix.ends_with(')')) {
        return None;
    }
    if !prefix.is_empty() {
        let dial = prefix.strip_prefix("dial ")?.strip_suffix(' ')?;
        if !right.contains(" error: ") {
            return None;
        }
        let (policy, decision) = if let Some((policy, rule)) = dial.rsplit_once(" (match ") {
            let (kind, payload) = rule.strip_suffix(')')?.split_once('/')?;
            (policy, matched(kind, payload))
        } else {
            (
                dial,
                if *mode == ClashMode::Rule {
                    Decision::NoMatch
                } else {
                    Decision::Bypass
                },
            )
        };
        return Some(Answer {
            decision,
            policy: policy.into(),
            node: None,
            failed: true,
        });
    }
    let (_, route) = right.split_once(' ')?;
    let (decision, used) = if let Some(used) = route.strip_prefix("using ") {
        (Decision::Bypass, used)
    } else if let Some(used) = route.strip_prefix("doesn't match any rule using ") {
        (Decision::NoMatch, used)
    } else {
        let (rule, used) = route.strip_prefix("match ")?.split_once(" using ")?;
        let (kind, payload) = match rule.split_once('(') {
            Some((kind, inner)) => (kind, inner.strip_suffix(')')?),
            None => (rule, ""),
        };
        (matched(kind, payload), used)
    };
    let split = used.strip_suffix(']').and_then(|body| {
        if known(used) {
            return None;
        }
        body.rmatch_indices('[')
            .find(|(at, _)| known(&body[..*at]) || &body[..*at] == "GLOBAL")
            .map(|(at, _)| (&body[..at], &body[at + 1..]))
            .or_else(|| body.split_once('['))
    });
    let (policy, node) = split.unwrap_or((used, used));
    Some(Answer {
        decision,
        policy: policy.into(),
        node: (node != "GLOBAL").then(|| node.to_owned()),
        failed: false,
    })
}

// In Global mode the log only names GLOBAL. The still-open connection
// records the node actually used, even through nested selectors.
async fn global_node(source: SocketAddr) -> Option<String> {
    let reply = timeout(Duration::from_millis(500), Handle::mihomo().get_connections())
        .await
        .ok()?
        .ok()?;
    let port = source.port().to_string();
    let ip = source.ip().to_string();
    reply
        .connections?
        .into_iter()
        .find(|c| c.metadata.network == Network::TCP && c.metadata.source_port == port && c.metadata.source_ip == ip)?
        .chains
        .into_iter()
        .next()
}

pub(crate) async fn test(
    input: &str,
    known: impl Fn(&str) -> bool + Send + Sync,
    invalid: String,
    timed_out: String,
) -> Result<Answer> {
    let target = destination(input).context(invalid)?;
    timeout(Duration::from_secs(10), async {
        let listener = mixed_listener().await?;
        let mut logs = Handle::mihomo().stream::<Log>("/logs?level=info").await?;
        let mut socket = TcpStream::connect(listener.address).await?;
        let source = socket.local_addr()?;
        let auth = listener.credentials.map_or_default(|(user, password)| {
            let encoded = STANDARD.encode(format!("{user}:{password}"));
            format!("Proxy-Authorization: Basic {encoded}\r\n")
        });
        let request = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n{auth}\r\n");
        socket.write_all(request.as_bytes()).await?;
        let mut status = [0; 12];
        socket.read_exact(&mut status).await?;
        ensure!(
            status.ends_with(b" 200"),
            "Proxy CONNECT failed (HTTP {})",
            String::from_utf8_lossy(&status[9..])
        );
        loop {
            let log = logs.recv().await.context("The core log stream closed")?;
            if let Some(mut answer) = parse_log(&log.payload, source, &listener.mode, &known) {
                if !answer.failed && answer.node.is_none() && answer.policy == "GLOBAL" {
                    answer.node = global_node(source).await;
                }
                return Ok(answer);
            }
        }
    })
    .await
    .context(timed_out)?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_authority_is_sent() {
        for (input, expected) in [
            ("example.com", "example.com:443"),
            ("http://example.com/path?q=1", "example.com:80"),
            ("https://EXAMPLE.COM:9443/a", "example.com:9443"),
            ("127.0.0.1:80", "127.0.0.1:80"),
            ("::1", "[::1]:443"),
            ("[::1]:8888", "[::1]:8888"),
            ("http://[2001:db8::1]/", "[2001:db8::1]:80"),
        ] {
            assert_eq!(destination(input).as_deref(), Some(expected));
        }
        for input in [
            "",
            "bad name",
            "test:0",
            "test:65536",
            "test:abc",
            "ftp://example.org",
            "x\r\nHost: bad",
            "user@example.com",
        ] {
            assert_eq!(destination(input), None, "{input}");
        }
    }

    #[test]
    fn decisions_are_bound_to_the_probe_socket() -> Result<()> {
        let ipv6 = parse_log(
            "[TCP] [::1]:55340 --> 127.0.0.1:55301 match Match using REJECT",
            "[::1]:55340".parse()?,
            &ClashMode::Rule,
            &|_| false,
        )
        .context("IPv6 probe")?;
        assert_eq!(ipv6.policy, "REJECT");
        let source = "127.0.0.1:6275".parse()?;
        let parse = |line| {
            parse_log(line, source, &ClashMode::Rule, &|name| {
                matches!(name, "Pick" | "🇯🇵 [group], B" | "A [1]")
            })
        };
        for line in [
            "[TCP] 127.0.0.1:62757 --> a:443 match Match using DIRECT",
            "[TCP] 127.0.0.2:6275 --> a:443 using DIRECT",
            "[UDP] 127.0.0.1:6275 --> a:443 using DIRECT",
        ] {
            assert!(parse(line).is_none());
        }
        for (line, decision, policy, node) in [
            (
                "[TCP] 127.0.0.1:6275 --> www.example.com:443 match DomainSuffix(example.com) using Pick[A, node]",
                matched("DomainSuffix", "example.com"),
                "Pick",
                Some("A, node"),
            ),
            (
                "[TCP] 127.0.0.1:6275(python.exe) --> 1.2.3.4:9 match Match using Pick[A, node]",
                matched("Match", ""),
                "Pick",
                Some("A, node"),
            ),
            (
                "[TCP] 127.0.0.1:6275 --> x:443 match DomainKeyword(blocked) using REJECT",
                matched("DomainKeyword", "blocked"),
                "REJECT",
                Some("REJECT"),
            ),
            (
                "[TCP] 127.0.0.1:6275 --> x:443 match Match using 🇯🇵 [group], B[🦊 [a], b]",
                matched("Match", ""),
                "🇯🇵 [group], B",
                Some("🦊 [a], b"),
            ),
            (
                "[TCP] 127.0.0.1:6275 --> x:443 match Match using A [1]",
                matched("Match", ""),
                "A [1]",
                Some("A [1]"),
            ),
            (
                "[TCP] dial B (match Domain/dead.test) 127.0.0.1:6275 --> dead.test:80 error: ...",
                matched("Domain", "dead.test"),
                "B",
                None,
            ),
            (
                "[TCP] dial DIRECT (match AND/((Domain,x.test) && (Network,tcp))) 127.0.0.1:6275 --> x.test:443 error: ...",
                matched("AND", "((Domain,x.test) && (Network,tcp))"),
                "DIRECT",
                None,
            ),
            (
                "[TCP] 127.0.0.1:6275 --> x:443 doesn't match any rule using DIRECT",
                Decision::NoMatch,
                "DIRECT",
                Some("DIRECT"),
            ),
            (
                "[TCP] 127.0.0.1:6275 --> x:443 using GLOBAL",
                Decision::Bypass,
                "GLOBAL",
                None,
            ),
            (
                "[TCP] 127.0.0.1:6275 --> x:443 using DIRECT",
                Decision::Bypass,
                "DIRECT",
                Some("DIRECT"),
            ),
            (
                "[TCP] dial DIRECT 127.0.0.1:6275 --> x:443 error: ...",
                Decision::NoMatch,
                "DIRECT",
                None,
            ),
        ] {
            let answer = parse(line).context("unparsed log")?;
            assert_eq!(answer.decision, decision);
            assert_eq!(answer.policy, policy);
            assert_eq!(answer.node.as_deref(), node);
            assert_eq!(answer.failed, line.contains("dial "));
        }
        Ok(())
    }
}
