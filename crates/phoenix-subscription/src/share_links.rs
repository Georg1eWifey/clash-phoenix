//! Turns pasted share links, or a Base64 list of them, into Mihomo proxy mappings.
pub use crate::error::InvalidShareLinks;
use anyhow::{Context as _, Result, bail, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD_NO_PAD_INDIFFERENT};
use serde_yaml_ng::{Mapping, Value};

const SCHEMES: [&str; 17] = [
    "ss",
    "ssr",
    "vmess",
    "vless",
    "trojan",
    "anytls",
    "hysteria2",
    "hy2",
    "hysteria",
    "hy",
    "tuic",
    "wireguard",
    "wg",
    "http",
    "https",
    "socks5",
    "socks",
];

#[derive(Debug, Default)]
pub struct ShareLinks {
    pub proxies: Vec<Mapping>,
    /// Lines that are not a supported share link.
    pub failed: usize,
    /// Where the first of them is, counted from 1.
    pub first_failed: Option<usize>,
}

impl ShareLinks {
    fn read(&mut self, line: &str, number: usize) {
        match parse_link(line) {
            Ok(proxy) => self.proxies.push(proxy),
            // A parser error can contain private fields from the link.
            Err(_) => {
                self.failed += 1;
                self.first_failed.get_or_insert(number);
            }
        }
    }
}

fn has_link(text: &str) -> bool {
    text.lines().any(|line| split_scheme(line).is_some())
}

fn decode_list(text: &str) -> Option<String> {
    decode_base64(text).filter(|text| has_link(text))
}

fn link_list(text: &str) -> Option<std::borrow::Cow<'_, str>> {
    let text = text.trim_start_matches('\u{feff}').trim();
    if has_link(text) {
        Some(text.into())
    } else {
        decode_list(text).map(Into::into)
    }
}

/// A single web URL in the subscription bar is always a subscription, even with a port or fragment.
pub fn is_node_paste(text: &str) -> bool {
    let text = text.trim_start_matches('\u{feff}').trim();
    if !text.contains(['\n', '\r']) && matches!(split_scheme(text), Some(("http" | "https", _))) {
        return false;
    }
    link_list(text).is_some()
}

/// Returns `None` when the text holds no share link, so the caller can read it as YAML.
pub fn parse(text: &str) -> Option<ShareLinks> {
    let text = link_list(text)?;
    let mut links = ShareLinks::default();
    for (index, line) in text.lines().enumerate().filter(|(_, line)| !line.trim().is_empty()) {
        // A Base64 list can sit on a line of its own among plain links.
        match split_scheme(line).is_none().then(|| decode_list(line)).flatten() {
            Some(list) => {
                for line in list.lines().filter(|line| !line.trim().is_empty()) {
                    links.read(line, index + 1);
                }
            }
            None => links.read(line, index + 1),
        }
    }
    Some(links)
}

/// An import goes straight to disk. Reject mixed input instead of silently dropping failed lines.
pub fn parse_all(text: &str) -> Result<Vec<Mapping>, InvalidShareLinks> {
    match parse(text) {
        Some(links) if links.failed == 0 && !links.proxies.is_empty() => Ok(links.proxies),
        links => Err(InvalidShareLinks {
            line: links.and_then(|links| links.first_failed),
        }),
    }
}

fn split_scheme(line: &str) -> Option<(&'static str, &str)> {
    let (scheme, rest) = line.trim().split_once("://")?;
    SCHEMES
        .into_iter()
        .find(|known| known.eq_ignore_ascii_case(scheme))
        .map(|known| (known, rest))
}

fn parse_link(line: &str) -> Result<Mapping> {
    let (scheme, rest) = split_scheme(line).context("unknown link type")?;
    let node = match scheme {
        "ss" => shadowsocks(rest)?,
        "ssr" => shadowsocks_r(rest)?,
        "vmess" => vmess(rest)?,
        "vless" => vless(rest)?,
        "trojan" => trojan(rest)?,
        "anytls" => anytls(rest)?,
        "hysteria2" | "hy2" => hysteria2(rest)?,
        "hysteria" | "hy" => hysteria(rest)?,
        "tuic" => tuic(rest)?,
        "wireguard" | "wg" => wireguard(rest)?,
        "http" | "https" => http(rest, scheme == "https")?,
        _ => socks(rest)?,
    };
    Ok(node.0)
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let escaped = (bytes[index] == b'%')
            .then(|| text.get(index + 1..index + 3))
            .flatten()
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        out.push(escaped.unwrap_or(bytes[index]));
        index += if escaped.is_some() { 3 } else { 1 };
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_owned())
}

/// Accepts both alphabets and any padding, but only when the result reads as text.
fn decode_base64(text: &str) -> Option<String> {
    let normalized: String = text
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .map(|ch| match ch {
            '-' => '+',
            '_' => '/',
            ch => ch,
        })
        .collect();
    let decoded = STANDARD_NO_PAD_INDIFFERENT.decode(normalized).ok()?;
    String::from_utf8(decoded)
        .ok()
        .filter(|text| !text.is_empty() && !text.chars().any(|ch| ch.is_control() && !ch.is_whitespace()))
}

fn decode_or_original(text: &str) -> String {
    decode_base64(text).unwrap_or_else(|| text.to_owned())
}

struct Query(Vec<(String, String)>);

impl Query {
    fn parse(raw: &str) -> Self {
        Self(
            raw.split('&')
                .filter(|part| !part.is_empty())
                .map(|part| {
                    let (key, value) = part.split_once('=').unwrap_or((part, ""));
                    (key.trim().replace('_', "-"), percent_decode(value))
                })
                .collect(),
        )
    }

    /// Clients disagree on the case of a key, as in `publickey` and `publicKey`.
    fn raw(&self, key: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(key))
            .map(|(_, value)| value.as_str())
    }

    /// The first of these keys with a value.
    fn get(&self, keys: &[&str]) -> Option<&str> {
        keys.iter()
            .find_map(|key| self.raw(key).filter(|value| !value.trim().is_empty()))
    }

    /// A key without a value counts as enabled.
    fn flag(&self, keys: &[&str]) -> Option<bool> {
        keys.iter()
            .find_map(|key| self.raw(key))
            .map(|value| matches!(value.trim().to_ascii_lowercase().as_str(), "" | "1" | "true"))
    }
}

struct Link {
    auth: Option<String>,
    host: String,
    port: Option<u16>,
    /// Port hopping list, such as `443,5000-6000`.
    ports: Option<String>,
    query: Query,
    name: Option<String>,
}

fn split_suffix(rest: &str) -> (&str, &str) {
    let (main, suffix) = rest.split_at(rest.find(['?', '#']).unwrap_or(rest.len()));
    let main = if suffix.starts_with('?') {
        main.strip_suffix('/').unwrap_or(main)
    } else {
        main
    };
    (main, suffix)
}

impl Link {
    fn parse(rest: &str) -> Result<Self> {
        let (main, suffix) = split_suffix(rest);
        let (auth, address) = main
            .rsplit_once('@')
            .map_or((None, main), |(auth, address)| (Some(percent_decode(auth)), address));
        Self::new(auth, address, suffix)
    }

    /// The decoded part is plain text, so `%`, `?` and `#` in a password stay as they are.
    fn parse_encoded(main: &str, suffix: &str) -> Result<Self> {
        let decoded = decode_base64(main).context("invalid Base64")?;
        let (auth, address) = decoded.rsplit_once('@').context("missing credentials")?;
        Self::new(Some(auth.to_owned()), address, suffix)
    }

    fn new(auth: Option<String>, address: &str, suffix: &str) -> Result<Self> {
        let (query, name) = suffix.split_once('#').map_or((suffix, None), |(query, name)| {
            let name = percent_decode(name).trim().to_owned();
            (query, (!name.is_empty()).then_some(name))
        });
        let (host, ports) = split_address(address.split('/').next().unwrap_or(address));
        ensure!(!host.is_empty(), "missing server");
        let port = ports
            .map(|ports| parse_port(ports.split([',', '-']).next().unwrap_or(ports)))
            .transpose()?;
        Ok(Self {
            auth: auth.filter(|auth| !auth.is_empty()),
            host: host.to_owned(),
            port,
            ports: ports.filter(|ports| ports.contains([',', '-'])).map(str::to_owned),
            query: Query::parse(query.strip_prefix('?').unwrap_or(query)),
            name,
        })
    }

    fn auth(&self) -> Result<&str> {
        self.auth.as_deref().context("missing credentials")
    }

    fn node(&self, kind: &str, label: &str, port: u16) -> Node {
        let port = self.port.unwrap_or(port);
        let name = self
            .name
            .as_deref()
            .or_else(|| self.query.get(&["remarks", "remark"]))
            .map_or_else(
                || format!("{label} {}:{port}", self.host),
                |name| name.trim().to_owned(),
            );
        Node::new(name, kind, &self.host, port)
    }

    fn user_and_password(&self, node: &mut Node) {
        let Some(auth) = self.auth.as_deref() else { return };
        let decoded = (!auth.contains(':')).then(|| decode_base64(auth)).flatten();
        let auth = decoded.as_deref().filter(|text| text.contains(':')).unwrap_or(auth);
        let (user, password) = auth
            .split_once(':')
            .map_or((auth, None), |(user, password)| (user, Some(password)));
        node.text("username", Some(user));
        node.text("password", password);
    }
}

fn split_address(address: &str) -> (&str, Option<&str>) {
    if let Some((host, port)) = address.strip_prefix('[').and_then(|rest| rest.split_once(']')) {
        return (host, port.strip_prefix(':'));
    }
    match address.rsplit_once(':') {
        // More than one colon without brackets is a bare IPv6 address.
        Some((host, port)) if !host.contains(':') => (host, Some(port)),
        _ => (address, None),
    }
}

fn parse_port(port: &str) -> Result<u16> {
    port.trim()
        .parse()
        .ok()
        .filter(|port| *port > 0)
        .context("invalid port")
}

struct Node(Mapping);

impl Node {
    fn new(name: String, kind: &str, server: &str, port: u16) -> Self {
        let mut node = Self(Mapping::new());
        node.set("name", name);
        node.set("type", kind);
        node.set("server", server);
        node.set("port", port);
        node
    }

    fn set(&mut self, key: &str, value: impl Into<Value>) {
        self.0.insert(key.into(), value.into());
    }

    fn text(&mut self, key: &str, value: Option<&str>) {
        if let Some(value) = value.filter(|value| !value.is_empty()) {
            self.set(key, value);
        }
    }

    fn list(&mut self, key: &str, value: Option<&str>) {
        let items: Vec<Value> = value
            .into_iter()
            .flat_map(|value| value.split(','))
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(Value::from)
            .collect();
        if !items.is_empty() {
            self.set(key, items);
        }
    }

    fn flag(&mut self, key: &str, value: Option<bool>) {
        if let Some(value) = value {
            self.set(key, value);
        }
    }

    fn number(&mut self, key: &str, value: Option<&str>) {
        if let Some(value) = value.and_then(|value| value.trim().parse::<u64>().ok()) {
            self.set(key, value);
        }
    }

    fn section(&mut self, key: &str, section: Self) {
        if !section.0.is_empty() {
            self.set(key, section.0);
        }
    }

    fn empty_section() -> Self {
        Self(Mapping::new())
    }

    fn skip_cert_verify(&mut self, query: &Query) {
        self.flag(
            "skip-cert-verify",
            query.flag(&["skip-cert-verify", "allowInsecure", "allow-insecure", "insecure"]),
        );
    }

    fn reality(&mut self, query: &Query) {
        let Some(key) = query.get(&["pbk"]) else { return };
        let mut options = Self::empty_section();
        options.set("public-key", key);
        options.text("short-id", query.get(&["sid"]));
        self.section("reality-opts", options);
        // Mihomo refuses every REALITY connection without a uTLS fingerprint.
        if !self.0.contains_key("client-fingerprint") {
            self.set("client-fingerprint", "chrome");
        }
    }

    /// Mihomo runs an unknown network as plain TCP, so refuse one here instead of adding a dead node.
    fn transport(&mut self, transport: &Transport<'_>) -> Result<()> {
        let Transport { host, path, .. } = *transport;
        let mut options = Self::empty_section();
        let (network, key) = match transport.kind.to_ascii_lowercase().as_str() {
            "tcp" | "raw" | "none" => return Ok(()),
            kind @ ("ws" | "websocket" | "httpupgrade") => {
                options.text("path", path);
                if let Some(host) = host {
                    let mut headers = Self::empty_section();
                    headers.set("Host", host);
                    options.section("headers", headers);
                }
                if kind == "httpupgrade" {
                    options.set("v2ray-http-upgrade", true);
                    options.set("v2ray-http-upgrade-fast-open", true);
                }
                ("ws", "ws-opts")
            }
            "grpc" => {
                options.text("grpc-service-name", transport.service.or(path));
                ("grpc", "grpc-opts")
            }
            "h2" => {
                options.list("host", host);
                options.text("path", path);
                ("h2", "h2-opts")
            }
            "http" => {
                options.set("path", vec![Value::from(path.unwrap_or("/"))]);
                if let Some(host) = host {
                    let mut headers = Self::empty_section();
                    headers.list("Host", Some(host));
                    options.section("headers", headers);
                }
                ("http", "http-opts")
            }
            "xhttp" | "splithttp" => {
                options.text("host", host);
                options.text("path", path);
                options.text("mode", transport.mode);
                ("xhttp", "xhttp-opts")
            }
            kind => bail!("unsupported transport {kind}"),
        };
        self.set("network", network);
        self.section(key, options);
        Ok(())
    }
}

/// Lists are allowed for the HTTP host, but a TLS server name is always a single one.
fn first_host(host: Option<&str>) -> Option<&str> {
    host?.split(',').map(str::trim).find(|host| !host.is_empty())
}

struct Transport<'a> {
    kind: &'a str,
    host: Option<&'a str>,
    path: Option<&'a str>,
    service: Option<&'a str>,
    mode: Option<&'a str>,
}

impl<'a> Transport<'a> {
    fn from_query(query: &'a Query) -> Self {
        let kind = query.get(&["type"]);
        Self {
            // Xray's `http` transport is HTTP/2. Its HTTP/1.1 disguise is a TCP header type.
            kind: match kind {
                None | Some("tcp" | "raw") if query.raw("headerType") == Some("http") => "http",
                Some("http") => "h2",
                kind => kind.or_else(|| query.get(&["obfs"])).unwrap_or("tcp"),
            },
            host: query.get(&["host", "obfsParam"]),
            path: query.get(&["path"]),
            service: query.get(&["serviceName"]),
            mode: query.get(&["mode"]),
        }
    }
}

// Links have no UDP field, and Mihomo's default is off for these types. It then skips the rule
// that chose the node, so UDP would leave through DIRECT.
fn shadowsocks(rest: &str) -> Result<Node> {
    let (main, suffix) = split_suffix(rest);
    // The older form encodes the credentials together with the server.
    let link = if main.contains('@') {
        Link::parse(rest)?
    } else {
        Link::parse_encoded(main, suffix)?
    };
    let auth = link.auth()?;
    let auth = if auth.contains(':') {
        auth.to_owned()
    } else {
        decode_or_original(auth)
    };
    let (cipher, password) = auth.split_once(':').context("missing cipher or password")?;
    ensure!(link.port.is_some(), "missing port");

    let mut node = link.node("ss", "SS", 0);
    node.set("udp", true);
    node.set(
        "cipher",
        match cipher {
            "chacha20-poly1305" => "chacha20-ietf-poly1305",
            cipher => cipher,
        },
    );
    node.set("password", password);
    if let Some(plugin) = link.query.get(&["plugin"]) {
        shadowsocks_plugin(&mut node, plugin)?;
    } else if let Some(options) = link.query.get(&["v2ray-plugin"]) {
        let options: Mapping = serde_json::from_str(&decode_or_original(options)).context("invalid plugin options")?;
        node.set("plugin", "v2ray-plugin");
        node.set("plugin-opts", options);
    }
    if link.query.flag(&["uot"]) == Some(true) {
        node.set("udp-over-tcp", true);
    }
    if link.query.flag(&["tfo"]) == Some(true) {
        node.set("tfo", true);
    }
    Ok(node)
}

fn shadowsocks_plugin(node: &mut Node, plugin: &str) -> Result<()> {
    let (name, options) = plugin.split_once(';').unwrap_or((plugin, ""));
    // The query decoded these already.
    let options = Query(
        options
            .split(';')
            .map(|option| option.split_once('=').unwrap_or((option, "")))
            .map(|(key, value)| (key.trim().to_owned(), value.to_owned()))
            .collect(),
    );
    let mut section = Node::empty_section();
    match name {
        "obfs-local" | "simple-obfs" => {
            node.set("plugin", "obfs");
            section.text("mode", options.get(&["obfs"]));
            section.text("host", options.get(&["obfs-host"]));
        }
        "v2ray-plugin" => {
            node.set("plugin", "v2ray-plugin");
            section.set("mode", options.get(&["mode"]).unwrap_or("websocket"));
            section.text("host", options.get(&["obfs-host", "host"]));
            section.text("path", options.get(&["path"]));
            section.flag("tls", options.flag(&["tls"]));
            section.skip_cert_verify(&options);
        }
        name => bail!("unsupported plugin {name}"),
    }
    node.section("plugin-opts", section);
    Ok(())
}

fn shadowsocks_r(rest: &str) -> Result<Node> {
    let decoded = decode_base64(rest).context("invalid ssr link")?;
    let (main, query) = decoded.split_once("/?").unwrap_or((&decoded, ""));
    // Read from the end, because an IPv6 server contains colons too.
    let mut parts = main.trim_end_matches('/').rsplitn(6, ':');
    let mut next = || parts.next().context("incomplete ssr link");
    let (password, obfs, cipher, protocol, port, server) = (next()?, next()?, next()?, next()?, next()?, next()?);
    let query = Query::parse(query);
    let decoded = |key: &str| query.get(&[key]).map(decode_or_original);

    let server = server.trim_matches(['[', ']']);
    let name = decoded("remarks").unwrap_or_else(|| server.to_owned());
    let mut node = Node::new(name.trim().to_owned(), "ssr", server, parse_port(port)?);
    node.set("udp", true);
    node.set("protocol", protocol);
    node.set("cipher", cipher);
    node.set("obfs", obfs);
    node.set("password", decode_or_original(password));
    node.text("protocol-param", decoded("protoparam").as_deref().map(str::trim));
    node.text("obfs-param", decoded("obfsparam").as_deref().map(str::trim));
    Ok(node)
}

fn vmess(rest: &str) -> Result<Node> {
    let (payload, alias) = rest
        .split_once('#')
        .map_or((rest, None), |(payload, tag)| (payload, Some(tag)));
    let Some(config) = decode_base64(payload)
        .and_then(|json| serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(&json).ok())
    else {
        return vmess_url(rest);
    };
    // Exporters disagree on whether ports, flags and IDs are strings or numbers.
    let text = |key: &str| {
        config
            .get(key)
            .and_then(|value| match value {
                serde_json::Value::String(text) => Some(text.trim().to_owned()),
                serde_json::Value::Number(number) => Some(number.to_string()),
                serde_json::Value::Bool(flag) => Some(flag.to_string()),
                _ => None,
            })
            .filter(|text| !text.is_empty())
    };
    let server = text("add").context("missing server")?;
    let port = parse_port(&text("port").context("missing port")?)?;
    let name = alias
        .map(percent_decode)
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty())
        .or_else(|| text("ps"))
        .or_else(|| text("remarks"))
        .unwrap_or_else(|| format!("VMess {server}:{port}"));

    let mut node = Node::new(name, "vmess", server.trim_matches(['[', ']']), port);
    node.set("udp", true);
    node.set("uuid", text("id").context("missing uuid")?);
    node.set(
        "alterId",
        text("aid").and_then(|id| id.parse::<u64>().ok()).unwrap_or_default(),
    );
    node.set("cipher", text("scy").unwrap_or_else(|| "auto".to_owned()));
    let lower = |key: &str| text(key).map(|value| value.to_ascii_lowercase());
    let (host, path, network) = (text("host"), text("path"), lower("net"));
    if lower("tls").is_some_and(|tls| matches!(tls.as_str(), "tls" | "1" | "true")) {
        node.set("tls", true);
        node.text(
            "servername",
            text("sni").as_deref().or_else(|| first_host(host.as_deref())),
        );
        node.list("alpn", text("alpn").as_deref());
        node.text("client-fingerprint", text("fp").as_deref());
    }
    let enabled = |value: String| matches!(value.as_str(), "1" | "true");
    let skip_verify = lower("verify_cert").map(|value| !enabled(value)).or_else(|| {
        ["insecure", "allowInsecure", "skip-cert-verify"]
            .into_iter()
            .find_map(lower)
            .map(enabled)
    });
    node.flag("skip-cert-verify", skip_verify);
    node.transport(&Transport {
        kind: match network.as_deref().unwrap_or("tcp") {
            "tcp" | "raw" if text("type").as_deref() == Some("http") => "http",
            "http" => "h2",
            network => network,
        },
        host: host.as_deref(),
        path: path.as_deref(),
        service: None,
        mode: None,
    })?;
    Ok(node)
}

/// `scheme://user@server:port?...`, where Shadowrocket encodes everything before the query.
fn parse_v2ray_url(rest: &str) -> Result<(Link, Option<String>)> {
    let (main, suffix) = split_suffix(rest);
    if main.contains('@') {
        return Ok((Link::parse(rest)?, None));
    }
    let mut link = Link::parse_encoded(main, suffix)?;
    let (cipher, id) = link
        .auth()?
        .split_once(':')
        .map(|(cipher, id)| (cipher.to_owned(), id.to_owned()))
        .context("missing uuid")?;
    link.auth = Some(id);
    Ok((link, Some(cipher)))
}

fn v2ray_options(node: &mut Node, query: &Query) -> Result<()> {
    node.set("udp", true);
    let security = query.get(&["security"]);
    let transport = Transport::from_query(query);
    if security.map_or_else(
        || query.flag(&["tls"]) == Some(true),
        |security| !security.eq_ignore_ascii_case("none"),
    ) {
        node.set("tls", true);
        node.text(
            "servername",
            query.get(&["sni", "peer"]).or_else(|| first_host(transport.host)),
        );
        node.list("alpn", query.get(&["alpn"]));
        node.text("client-fingerprint", query.get(&["fp"]));
        node.skip_cert_verify(query);
        node.reality(query);
    }
    node.transport(&transport)
}

fn vmess_url(rest: &str) -> Result<Node> {
    let (link, cipher) = parse_v2ray_url(rest)?;
    ensure!(link.port.is_some(), "missing port");
    let mut node = link.node("vmess", "VMess", 0);
    node.set("uuid", link.auth()?);
    node.set(
        "alterId",
        link.query
            .get(&["alterId", "aid"])
            .and_then(|id| id.parse::<u64>().ok())
            .unwrap_or_default(),
    );
    node.set(
        "cipher",
        cipher
            .as_deref()
            .or_else(|| link.query.get(&["encryption"]))
            .unwrap_or("auto"),
    );
    v2ray_options(&mut node, &link.query)?;
    Ok(node)
}

fn vless(rest: &str) -> Result<Node> {
    let (link, _) = parse_v2ray_url(rest)?;
    ensure!(link.port.is_some(), "missing port");
    let mut node = link.node("vless", "VLESS", 0);
    node.set("uuid", link.auth()?);
    node.text("flow", link.query.get(&["flow"]).filter(|flow| *flow != "none"));
    node.text(
        "encryption",
        link.query.get(&["encryption"]).filter(|value| *value != "none"),
    );
    v2ray_options(&mut node, &link.query)?;
    Ok(node)
}

fn trojan(rest: &str) -> Result<Node> {
    let link = Link::parse(rest)?;
    let query = &link.query;
    let mut node = link.node("trojan", "Trojan", 443);
    node.set("udp", true);
    node.set("password", link.auth()?);
    node.text("sni", query.get(&["sni", "peer"]));
    node.list("alpn", query.get(&["alpn"]));
    node.text("fingerprint", query.get(&["fingerprint"]));
    node.text("client-fingerprint", query.get(&["client-fingerprint", "fp"]));
    node.skip_cert_verify(query);
    node.reality(query);
    if let Some(["ss", method, password]) = query
        .get(&["encryption"])
        .and_then(|value| <[&str; 3]>::try_from(value.split(';').collect::<Vec<_>>()).ok())
    {
        let mut options = Node::empty_section();
        options.set("enabled", true);
        options.set("method", method);
        options.set("password", password);
        node.section("ss-opts", options);
    }
    node.transport(&Transport::from_query(query))?;
    Ok(node)
}

fn anytls(rest: &str) -> Result<Node> {
    let link = Link::parse(rest)?;
    let query = &link.query;
    let mut node = link.node("anytls", "AnyTLS", 443);
    // `user:password` is accepted too, but an encoded colon belongs to the password.
    let raw = split_suffix(rest).0.rsplit_once('@').map_or("", |(auth, _)| auth);
    let password = raw.split_once(':').map(|(_, password)| percent_decode(password));
    node.set("password", password.as_deref().map_or_else(|| link.auth(), Ok)?);
    node.set("udp", query.flag(&["udp"]).unwrap_or(true));
    node.text("sni", query.get(&["sni"]));
    node.list("alpn", query.get(&["alpn"]));
    node.text("fingerprint", query.get(&["fingerprint", "hpkp"]));
    node.text("client-fingerprint", query.get(&["client-fingerprint", "fp"]));
    node.skip_cert_verify(query);
    for key in [
        "idle-session-check-interval",
        "idle-session-timeout",
        "min-idle-session",
    ] {
        node.number(key, query.get(&[key]));
    }
    Ok(node)
}

fn hysteria2(rest: &str) -> Result<Node> {
    let link = Link::parse(rest)?;
    let query = &link.query;
    let mut node = link.node("hysteria2", "Hysteria2", 443);
    node.set("password", link.auth()?);
    node.text("ports", query.get(&["mport"]).or(link.ports.as_deref()));
    node.text("sni", query.get(&["sni", "peer"]));
    node.text("obfs", query.get(&["obfs"]).filter(|obfs| *obfs != "none"));
    node.text("obfs-password", query.get(&["obfs-password"]));
    node.text("fingerprint", query.get(&["pinSHA256"]));
    node.list("alpn", query.get(&["alpn"]));
    node.skip_cert_verify(query);
    node.flag("tfo", query.flag(&["fastopen"]));
    Ok(node)
}

fn hysteria(rest: &str) -> Result<Node> {
    let link = Link::parse(rest)?;
    let query = &link.query;
    let mut node = link.node("hysteria", "Hysteria", 443);
    node.text("auth-str", query.get(&["auth"]).or(link.auth.as_deref()));
    node.text("ports", query.get(&["mport"]).or(link.ports.as_deref()));
    node.text("up", query.get(&["upmbps", "up"]));
    node.text("down", query.get(&["downmbps", "down"]));
    // `obfs=xplus` names the method; Mihomo wants the password.
    node.text(
        "obfs",
        query
            .get(&["obfsParam"])
            .or_else(|| query.get(&["obfs"]).filter(|obfs| *obfs != "xplus")),
    );
    node.set("protocol", query.get(&["protocol"]).unwrap_or("udp"));
    node.text("sni", query.get(&["sni", "peer"]));
    node.list("alpn", query.get(&["alpn"]));
    for key in ["fingerprint", "ca", "ca-str"] {
        node.text(key, query.get(&[key]));
    }
    for key in ["recv-window-conn", "recv-window"] {
        node.number(key, query.get(&[key]));
    }
    for key in ["fast-open", "disable-mtu-discovery"] {
        node.flag(key, query.flag(&[key]));
    }
    node.skip_cert_verify(query);
    Ok(node)
}

fn tuic(rest: &str) -> Result<Node> {
    let link = Link::parse(rest)?;
    let query = &link.query;
    let mut node = link.node("tuic", "TUIC", 443);
    // Version 4 has a token in place of the ID and password.
    if let Some((uuid, password)) = link.auth()?.split_once(':') {
        node.set("uuid", uuid);
        node.set("password", password);
    } else {
        node.set("token", link.auth()?);
    }
    node.text(
        "congestion-controller",
        query.get(&["congestion-controller", "congestion-control"]),
    );
    for key in ["ip", "udp-relay-mode", "sni"] {
        node.text(key, query.get(&[key]));
    }
    for key in [
        "heartbeat-interval",
        "request-timeout",
        "max-udp-relay-packet-size",
        "max-open-streams",
    ] {
        node.number(key, query.get(&[key]));
    }
    for key in ["disable-sni", "reduce-rtt", "fast-open"] {
        node.flag(key, query.flag(&[key]));
    }
    node.list("alpn", query.get(&["alpn"]));
    node.skip_cert_verify(query);
    Ok(node)
}

fn wireguard(rest: &str) -> Result<Node> {
    let link = Link::parse(rest)?;
    let query = &link.query;
    let mut node = link.node("wireguard", "WireGuard", 443);
    node.set("private-key", link.auth()?);
    node.set("udp", query.flag(&["udp"]).unwrap_or(true));
    for address in query
        .get(&["address", "ip"])
        .into_iter()
        .flat_map(|list| list.split(','))
    {
        let address = address.split('/').next().unwrap_or(address);
        match address.trim().trim_matches(['[', ']']).parse() {
            Ok(std::net::IpAddr::V4(ip)) => node.set("ip", ip.to_string()),
            Ok(std::net::IpAddr::V6(ip)) => node.set("ipv6", ip.to_string()),
            Err(_) => {}
        }
    }
    node.text("public-key", query.get(&["publickey", "public-key"]));
    node.text("pre-shared-key", query.get(&["pre-shared-key", "presharedkey"]));
    node.text("dialer-proxy", query.get(&["dialer-proxy"]));
    node.list("allowed-ips", query.get(&["allowed-ips"]));
    node.list("dns", query.get(&["dns"]));
    node.number("mtu", query.get(&["mtu"]));
    node.flag("remote-dns-resolve", query.flag(&["remote-dns-resolve"]));
    if let Some(list) = query.get(&["reserved"]) {
        let bytes: Option<Vec<u8>> = if list.contains(',') {
            list.split(',').map(|byte| byte.trim().parse().ok()).collect()
        } else {
            STANDARD_NO_PAD_INDIFFERENT.decode(list).ok()
        };
        let bytes = bytes
            .filter(|bytes| bytes.len() == 3)
            .context("invalid reserved bytes")?;
        node.set("reserved", bytes.into_iter().map(Value::from).collect::<Vec<_>>());
    }
    Ok(node)
}

/// Some clients encode the server together with the credentials.
fn proxy_server(rest: &str) -> Result<Link> {
    let (main, suffix) = split_suffix(rest);
    Link::parse_encoded(main, suffix).or_else(|_| Link::parse(rest))
}

fn http(rest: &str, tls: bool) -> Result<Node> {
    let link = proxy_server(rest)?;
    let mut node = link.node("http", "HTTP", if tls { 443 } else { 80 });
    link.user_and_password(&mut node);
    node.flag("tls", link.query.flag(&["tls"]).or_else(|| tls.then_some(true)));
    node.text("sni", link.query.get(&["sni", "peer"]));
    proxy_server_options(&mut node, &link.query);
    Ok(node)
}

fn socks(rest: &str) -> Result<Node> {
    let link = proxy_server(rest)?;
    let mut node = link.node("socks5", "SOCKS5", 1080);
    link.user_and_password(&mut node);
    node.flag("tls", link.query.flag(&["tls"]));
    node.flag("udp", link.query.flag(&["udp"]));
    proxy_server_options(&mut node, &link.query);
    Ok(node)
}

fn proxy_server_options(node: &mut Node, query: &Query) {
    node.text("fingerprint", query.get(&["fingerprint"]));
    node.text("ip-version", query.get(&["ip-version"]));
    node.skip_cert_verify(query);
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
    use serde_json::json;

    fn parsed(link: &str) -> Result<serde_json::Value> {
        Ok(serde_json::to_value(parse_link(link)?)?)
    }

    #[test]
    fn reads_shadowsocks_in_every_common_form() -> Result<()> {
        let expected = json!({
            "name": "节点 1", "type": "ss", "server": "example.com", "port": 8388,
            "cipher": "aes-256-gcm", "password": "pa:ss", "udp": true,
        });
        let name = "#%E8%8A%82%E7%82%B9%201";
        let user = URL_SAFE_NO_PAD.encode("aes-256-gcm:pa:ss");
        let whole = STANDARD.encode("aes-256-gcm:pa:ss@example.com:8388");
        let symbols = STANDARD.encode("aes-256-gcm:p#a?s%41@example.com:8388");
        assert_eq!(parsed(&format!("ss://{symbols}#S"))?["password"], "p#a?s%41");
        for link in [
            format!("ss://{user}@example.com:8388{name}"),
            format!("SS://{whole}{name}"),
            format!("ss://aes-256-gcm:pa%3Ass@example.com:8388/{name}"),
        ] {
            assert_eq!(parsed(&link)?, expected, "{link}");
        }

        let plugin = parsed(&format!(
            "ss://{user}@[2001:db8::1]:443?plugin=obfs-local%3Bobfs%3Dhttp%3Bobfs-host%3Dcdn.test"
        ))?;
        assert_eq!(plugin["server"], "2001:db8::1");
        assert_eq!(plugin["plugin"], "obfs");
        assert_eq!(plugin["plugin-opts"], json!({"mode": "http", "host": "cdn.test"}));
        Ok(())
    }

    #[test]
    fn reads_ssr_with_an_ipv6_server() -> Result<()> {
        let encode = |text: &str| URL_SAFE_NO_PAD.encode(text);
        let link = encode(&format!(
            "2001:db8::1:8443:auth_aes128_md5:aes-128-ctr:tls1.2_ticket_auth:{}/?remarks={}&obfsparam={}",
            encode("secret"),
            encode("香港"),
            encode("cdn.test"),
        ));
        assert_eq!(
            parsed(&format!("ssr://{link}"))?,
            json!({
                "name": "香港", "type": "ssr", "server": "2001:db8::1", "port": 8443,
                "protocol": "auth_aes128_md5", "cipher": "aes-128-ctr", "obfs": "tls1.2_ticket_auth",
                "password": "secret", "obfs-param": "cdn.test", "udp": true,
            })
        );
        Ok(())
    }

    #[test]
    fn reads_vmess_from_json_and_shadowrocket() -> Result<()> {
        let config = STANDARD.encode(
            r#"{"ps":"ws","add":"example.com","port":"443","id":"u-1","aid":0,"net":"ws","host":"cdn.test","path":"/ray","tls":"tls"}"#,
        );
        let expected = json!({
            "name": "ws", "type": "vmess", "server": "example.com", "port": 443,
            "uuid": "u-1", "alterId": 0, "cipher": "auto", "tls": true, "servername": "cdn.test",
            "network": "ws", "ws-opts": {"path": "/ray", "headers": {"Host": "cdn.test"}}, "udp": true,
        });
        assert_eq!(parsed(&format!("vmess://{config}"))?, expected);
        assert_eq!(parsed(&format!("vmess://{config}#New%20Name"))?["name"], "New Name");

        let main = STANDARD.encode("auto:u-1@example.com:443");
        let link = format!("vmess://{main}?remarks=ws&obfs=websocket&obfsParam=cdn.test&path=/ray&tls=1");
        assert_eq!(parsed(&link)?, expected);
        Ok(())
    }

    #[test]
    fn reads_vless_reality_without_turning_websocket_into_http_upgrade() -> Result<()> {
        assert_eq!(
            parsed(
                "vless://u-1@example.com:443?encryption=none&flow=xtls-rprx-vision&security=reality\
                 &sni=site.test&fp=chrome&pbk=key_-1&sid=0123&type=tcp#Reality"
            )?,
            json!({
                "name": "Reality", "type": "vless", "server": "example.com", "port": 443, "uuid": "u-1",
                "flow": "xtls-rprx-vision", "tls": true, "servername": "site.test",
                "client-fingerprint": "chrome", "reality-opts": {"public-key": "key_-1", "short-id": "0123"}, "udp": true,
            })
        );
        let websocket = parsed("vless://u-1@example.com:80?type=ws&path=%2Fray&host=cdn.test")?;
        assert_eq!(
            websocket["ws-opts"],
            json!({"path": "/ray", "headers": {"Host": "cdn.test"}})
        );
        assert!(websocket.get("tls").is_none());
        let grpc = parsed("vless://u-1@example.com:443?type=grpc&serviceName=tunnel&security=tls")?;
        assert_eq!(grpc["grpc-opts"], json!({"grpc-service-name": "tunnel"}));
        Ok(())
    }

    #[test]
    fn reads_the_remaining_link_types() -> Result<()> {
        for (link, expected) in [
            (
                "trojan://p%40ss@example.com?sni=site.test&allowInsecure=1&fp=chrome#T",
                json!({"name": "T", "type": "trojan", "server": "example.com", "port": 443, "password": "p@ss",
                    "sni": "site.test", "client-fingerprint": "chrome", "skip-cert-verify": true, "udp": true}),
            ),
            (
                "hy2://pw@example.com:443,5000-6000/?insecure=0&obfs=salamander&obfs-password=x#H",
                json!({"name": "H", "type": "hysteria2", "server": "example.com", "port": 443, "password": "pw",
                    "ports": "443,5000-6000", "obfs": "salamander", "obfs-password": "x", "skip-cert-verify": false}),
            ),
            (
                "tuic://u-1:pw@example.com:8443?congestion_control=bbr&alpn=h3,spdy#Q",
                json!({"name": "Q", "type": "tuic", "server": "example.com", "port": 8443, "uuid": "u-1",
                    "password": "pw", "congestion-controller": "bbr", "alpn": ["h3", "spdy"]}),
            ),
            (
                "wg://a+b%3D@example.com:51820?publickey=c+d=&address=10.0.0.2/32,fd00::2/128&reserved=1,2,3#W",
                json!({"name": "W", "type": "wireguard", "server": "example.com", "port": 51820,
                    "private-key": "a+b=", "udp": true, "ip": "10.0.0.2", "ipv6": "fd00::2",
                    "public-key": "c+d=", "reserved": [1, 2, 3]}),
            ),
            (
                "anytls://pw@example.com:8443?sni=site.test",
                json!({"name": "AnyTLS example.com:8443", "type": "anytls", "server": "example.com", "port": 8443,
                    "password": "pw", "udp": true, "sni": "site.test"}),
            ),
            (
                "socks5://user:pw@127.0.0.1:1080#S",
                json!({"name": "S", "type": "socks5", "server": "127.0.0.1", "port": 1080,
                    "username": "user", "password": "pw"}),
            ),
        ] {
            assert_eq!(parsed(link)?, expected, "{link}");
        }
        Ok(())
    }

    #[test]
    fn rejects_transports_that_would_silently_become_plain_tcp() {
        let kcp = STANDARD.encode(r#"{"ps":"k","add":"example.com","port":443,"id":"u-1","net":"kcp","type":"none"}"#);
        for link in [
            format!("vmess://{kcp}"),
            "vless://u-1@example.com:443?type=kcp".to_owned(),
            "trojan://pw@example.com:443?type=quic".to_owned(),
        ] {
            assert!(parse_link(&link).is_err(), "{link}");
        }
        for kind in ["tcp", "raw", "none", ""] {
            assert!(
                parse_link(&format!("vless://u-1@example.com:443?type={kind}")).is_ok(),
                "{kind}"
            );
        }
    }

    #[test]
    fn the_http_header_applies_only_to_tcp() -> Result<()> {
        for (query, network) in [
            ("type=ws&headerType=http", "ws"),
            ("type=tcp&headerType=http", "http"),
            ("type=http", "h2"),
        ] {
            assert_eq!(
                parsed(&format!("vless://u-1@example.com:443?{query}"))?["network"],
                network
            );
        }
        Ok(())
    }

    #[test]
    fn reads_the_variants_other_clients_export() -> Result<()> {
        let vmess = STANDARD.encode(
            r#"{"add":"example.com","port":443,"id":"u-1","net":"HTTP","tls":"TLS","host":"a.test,b.test","insecure":"1"}"#,
        );
        let vmess = parsed(&format!("vmess://{vmess}"))?;
        assert_eq!(vmess["servername"], "a.test");
        assert_eq!(vmess["h2-opts"]["host"], json!(["a.test", "b.test"]));
        assert_eq!(vmess["skip-cert-verify"], true);

        let plain = parsed("vless://u-1@example.com:80?security=NONE")?;
        assert!(plain.get("tls").is_none());

        let wireguard = parsed("wg://k@example.com:51820?publicKey=p&address=10.0.0.2&reserved=AQID")?;
        assert_eq!(wireguard["public-key"], "p");
        assert_eq!(wireguard["reserved"], json!([1, 2, 3]));

        assert_eq!(parsed("anytls://pa%3Ass@example.com")?["password"], "pa:ss");
        assert_eq!(parsed("anytls://user:pa%3Ass@example.com")?["password"], "pa:ss");

        let socks = parsed(&format!("socks://{}#S", STANDARD.encode("user:pw@example.com:1080")))?;
        assert_eq!(
            (&socks["server"], &socks["password"]),
            (&json!("example.com"), &json!("pw"))
        );

        let plugin = "v2ray-plugin;mode=quic;tls;path=/a%20b;skip-cert-verify=true";
        let plugin = plugin.replace('%', "%25").replace(';', "%3B").replace('=', "%3D");
        assert_eq!(
            parsed(&format!("ss://aes-128-gcm:pw@example.com:443?plugin={plugin}"))?["plugin-opts"],
            json!({"mode": "quic", "path": "/a%20b", "tls": true, "skip-cert-verify": true})
        );
        Ok(())
    }

    #[test]
    fn reality_always_has_the_fingerprint_mihomo_requires() -> Result<()> {
        for link in [
            "vless://u-1@example.com:443?security=reality&pbk=k",
            "trojan://pw@example.com:443?pbk=k",
        ] {
            assert_eq!(parsed(link)?["client-fingerprint"], "chrome");
            assert_eq!(parsed(&format!("{link}&fp=firefox"))?["client-fingerprint"], "firefox");
        }
        Ok(())
    }

    #[test]
    fn distinguishes_node_pastes_from_subscription_urls() {
        for raw in [
            "https://example.com:443/sub?token=x#tag",
            " HTTP://example.com ",
            "x",
            "",
        ] {
            assert!(!is_node_paste(raw));
        }
        let links = "trojan://pw@example.com#A\r\nvless://u@example.com:443#B";
        for raw in [
            links,
            &URL_SAFE_NO_PAD.encode(links),
            "VMESS://bad",
            "https://example.com\nss://bad",
        ] {
            assert!(is_node_paste(raw));
        }
    }

    #[test]
    fn separates_links_from_yaml_and_counts_bad_lines() -> Result<()> {
        assert!(parse("name: Node\ntype: ss\nserver: example.com\nicon: https://example.com/a.png").is_none());
        assert!(parse("- {name: Node, type: direct}").is_none());

        let list = "trojan://pw@example.com:443#A\n\nvless://broken\nsocks5://127.0.0.1:0\n";
        for text in [list.to_owned(), STANDARD.encode(list)] {
            let links = parse(&text).context("links were not recognized")?;
            assert_eq!(links.proxies.len(), 1);
            assert_eq!(links.failed, 2);
        }
        assert_eq!(parse_all(list).err().and_then(|error| error.line), Some(3));

        // A list pasted below plain links.
        let mixed = format!(
            "trojan://pw@example.com:443#A\n{}",
            STANDARD.encode("trojan://pw@example.com:443#B")
        );
        assert_eq!(parse_all(&mixed)?.len(), 2);
        Ok(())
    }
}
