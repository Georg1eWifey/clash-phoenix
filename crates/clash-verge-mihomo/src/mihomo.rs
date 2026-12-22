// Adapted from clash-verge-rev/tauri-plugin-mihomo @ 43648f00f599762d7db96179d6737046cbf293b4 (GPL-3.0-only).

use std::{collections::HashMap, sync::Arc, time::Duration};

use arc_swap::{ArcSwap, Guard};
use futures::{Stream, StreamExt as _};
use http::{
    HeaderMap, HeaderValue,
    header::{AUTHORIZATION, CONTENT_TYPE, HOST},
};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use reqwest::{Method, RequestBuilder, Response};
use serde_json::json;
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::{
    client_async, connect_async,
    tungstenite::{Message, client::IntoClientRequest as _, protocol::CloseFrame as ProtocolCloseFrame},
};
use uuid::Uuid;

use crate::{
    DEFAULT_REQUEST_TIMEOUT, DOWNLOAD_FILE_TIMEOUT, Error, LONG_OPERATION_TIMEOUT, PROVIDER_UPDATE_TIMEOUT, Result,
    models::{
        BaseConfig, ConnectionManager, Connections, CoreUpdaterChannel, ErrorResponse, Groups, LogLevel, MihomoVersion,
        Protocol, Proxies, Proxy, ProxyDelay, ProxyProvider, ProxyProviders, RuleProviders, Rules, WsConnectionId,
    },
    rules::{RuleDecoder, RuleRef},
    stream::{WsReadKind, WsStream, connect_to_socket},
};

const STREAM_CHANNEL_CAPACITY: usize = 4;

/// Named pipe listeners publish a fresh instance after accepting a client.
/// During parallel dashboard startup a second open can hit ERROR_PIPE_BUSY.
/// Only retry a failed *connect*, before any request body has been sent.
trait ControllerRequest {
    fn send_controller(self) -> impl Future<Output = reqwest::Result<Response>> + Send;
}

impl ControllerRequest for RequestBuilder {
    async fn send_controller(self) -> reqwest::Result<Response> {
        #[cfg(not(windows))]
        return self.send().await;

        #[cfg(windows)]
        {
            let (client, request) = self.build_split();
            let request = request?;
            let mut retry = crate::stream::PipeRetry::default();
            while let Some(attempt) = request.try_clone() {
                match client.execute(attempt).await {
                    Err(error) if error.is_connect() && retry.wait(&error).await => {}
                    result => return result,
                }
            }
            client.execute(request).await
        }
    }
}

fn format_json_or_string(text: &str) -> String {
    if serde_json::from_str::<serde::de::IgnoredAny>(text).is_ok() {
        text.to_owned()
    } else {
        json!(text).to_string()
    }
}

fn websocket_message_to_text(
    message: std::result::Result<Message, tokio_tungstenite::tungstenite::Error>,
) -> (Option<String>, bool) {
    match message {
        Ok(Message::Text(text)) => (Some(text.to_string()), false),
        Ok(Message::Close(_)) => (None, true),
        Ok(Message::Binary(_) | Message::Ping(_) | Message::Pong(_) | Message::Frame(_)) => (None, false),
        Err(err) => {
            log::warn!("websocket error: {err}");
            let error_message = Error::from(err).to_string();
            (Some(format_json_or_string(&error_message)), true)
        }
    }
}

#[derive(serde::Deserialize)]
struct ConnectionsCount {
    connections: Option<Vec<serde::de::IgnoredAny>>,
}

fn connections_count_from_text(text: &str) -> Option<usize> {
    serde_json::from_str::<ConnectionsCount>(text)
        .ok()
        .map(|payload| payload.connections.as_deref().unwrap_or_default().len())
}

fn split_endpoint(endpoint: &str) -> (&str, Option<&str>) {
    match endpoint.split_once('?') {
        Some((path, query)) if !query.is_empty() => (path, Some(query)),
        Some((path, _)) => (path, None),
        None => (endpoint, None),
    }
}

fn format_queries(queries: Option<&[(&str, &str)]>) -> Option<String> {
    let queries = queries?;
    if queries.is_empty() {
        return None;
    }
    let mut out = String::new();
    for (index, (k, v)) in queries.iter().enumerate() {
        if index > 0 {
            out.push('&');
        }
        out.push_str(k);
        out.push('=');
        out.push_str(v);
    }
    Some(out)
}

fn encode_segment(value: &str) -> String {
    utf8_percent_encode(value, NON_ALPHANUMERIC).to_string()
}

async fn extract_error_message(response: Response, fallback: String) -> String {
    response
        .json::<ErrorResponse>()
        .await
        .map_or_else(|e| format!("{fallback}, {e}"), |err_res| err_res.message)
}

async fn expect_success<F>(response: Response, fallback: F) -> Result<Response>
where
    F: FnOnce() -> String,
{
    if response.status().is_success() {
        return Ok(response);
    }
    Err(Error::FailedResponse(extract_error_message(response, fallback()).await))
}

async fn parse_delay_response<F>(response: Response, fallback: F, label: &str) -> Result<ProxyDelay>
where
    F: FnOnce() -> String,
{
    if response.status().is_success() {
        return Ok(response.json::<ProxyDelay>().await?);
    }
    // Mihomo reports per-node timeout/unreachable as a non-2xx JSON ErrorResponse.
    match response.json::<ErrorResponse>().await {
        Ok(err_res) => {
            log::debug!("{label} error: {}", err_res.message);
            Ok(ProxyDelay { delay: 0 })
        }
        Err(e) => Err(Error::FailedResponse(format!("{}, {e}", fallback()))),
    }
}

enum JsonFrameAction<T> {
    Forward(T),
    Ignore,
    Close,
}

fn decode_ws_json_frame<T: serde::de::DeserializeOwned>(
    id: WsConnectionId,
    message: Option<std::result::Result<Message, tokio_tungstenite::tungstenite::Error>>,
) -> JsonFrameAction<T> {
    match message {
        Some(Ok(Message::Text(text))) => match serde_json::from_str::<T>(&text) {
            Ok(value) => JsonFrameAction::Forward(value),
            Err(err) => {
                log::warn!("failed to decode websocket json frame on [{id}]: {err}");
                JsonFrameAction::Ignore
            }
        },
        Some(Ok(Message::Close(_))) | None => {
            log::debug!("stream [{id}] closed");
            JsonFrameAction::Close
        }
        Some(Ok(Message::Binary(_) | Message::Ping(_) | Message::Pong(_) | Message::Frame(_))) => {
            JsonFrameAction::Ignore
        }
        Some(Err(err)) => {
            log::warn!("websocket error on [{id}]: {err}");
            JsonFrameAction::Close
        }
    }
}

fn handle_reader_event<F>(
    id: WsConnectionId,
    message: Option<std::result::Result<Message, tokio_tungstenite::tungstenite::Error>>,
    on_message: &F,
) -> bool
where
    F: Fn(&str) -> bool,
{
    let Some(message) = message else {
        log::debug!("connection [{id}] stream ended");
        return false;
    };
    let (body, should_close) = websocket_message_to_text(message);
    let keep_reader = body.as_deref().is_none_or(on_message);
    if should_close {
        log::debug!("connection [{id}] closed");
    } else if !keep_reader {
        log::debug!("message receiver dropped, closing websocket connection [{id}]");
    }
    !should_close && keep_reader
}

fn spawn_ws_reader<R, F>(
    manager: ConnectionManager,
    id: WsConnectionId,
    mut reader: R,
    mut cancel_reader_rx: oneshot::Receiver<()>,
    on_message: F,
) where
    R: Stream<Item = std::result::Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin + Send + 'static,
    F: Fn(&str) -> bool + Send + 'static,
{
    tokio::spawn(async move {
        loop {
            let message = tokio::select! {
                biased;
                _ = &mut cancel_reader_rx => {
                    log::debug!("connection [{id}] reader cancelled");
                    manager.remove_writer(&id);
                    break;
                }
                message = reader.next() => message,
            };
            if !handle_reader_event(id, message, &on_message) {
                manager.untrack(&id);
                break;
            }
        }
    });
}

fn spawn_ws_json_stream<R, T: serde::de::DeserializeOwned + Send + 'static>(
    manager: ConnectionManager,
    id: WsConnectionId,
    mut reader: R,
    mut cancel_reader_rx: oneshot::Receiver<()>,
    tx: mpsc::Sender<T>,
) where
    R: Stream<Item = std::result::Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        loop {
            let next_message = tokio::select! {
                biased;
                _ = &mut cancel_reader_rx => {
                    log::debug!("stream [{id}] cancelled");
                    manager.remove_writer(&id);
                    break;
                }
                () = tx.closed() => {
                    log::debug!("stream [{id}] receiver dropped, closing websocket connection");
                    manager.untrack(&id);
                    break;
                }
                message = reader.next() => message,
            };

            let value = match decode_ws_json_frame(id, next_message) {
                JsonFrameAction::Forward(value) => value,
                JsonFrameAction::Ignore => continue,
                JsonFrameAction::Close => {
                    manager.untrack(&id);
                    break;
                }
            };

            let sent = tokio::select! {
                biased;
                _ = &mut cancel_reader_rx => {
                    log::debug!("stream [{id}] cancelled while sending");
                    manager.remove_writer(&id);
                    break;
                }
                res = tx.send(value) => res,
            };
            if sent.is_err() {
                log::debug!("stream [{id}] receiver dropped, closing websocket connection");
                manager.untrack(&id);
                break;
            }
        }
    });
}

#[derive(Clone, Debug)]
pub struct MihomoContext {
    protocol: Protocol,
    external_host: Option<String>,
    external_port: Option<u16>,
    secret: Option<String>,
    socket_path: Option<String>,
    request_timeout: Duration,
    client: Option<reqwest::Client>,
    client_error: Option<String>,
}

impl MihomoContext {
    pub const fn new(
        protocol: Protocol,
        external_host: Option<String>,
        external_port: Option<u16>,
        secret: Option<String>,
        socket_path: Option<String>,
        request_timeout: Duration,
        client: reqwest::Client,
    ) -> Self {
        Self {
            protocol,
            external_host,
            external_port,
            secret,
            socket_path,
            request_timeout,
            client: Some(client),
            client_error: None,
        }
    }

    pub fn build_client(protocol: &Protocol, socket_path: Option<&str>) -> Result<reqwest::Client> {
        let mut builder = reqwest::ClientBuilder::new().no_proxy();
        match protocol {
            Protocol::Http => Ok(builder.build()?),
            Protocol::LocalSocket => {
                let Some(socket_path) = socket_path.filter(|path| !path.is_empty()) else {
                    return Err(Error::MissingPathParameter("socket_path".into()));
                };
                #[cfg(windows)]
                {
                    builder = builder
                        .windows_named_pipe(socket_path)
                        .redirect(reqwest::redirect::Policy::none());
                }
                #[cfg(unix)]
                {
                    builder = builder
                        .unix_socket(socket_path)
                        .redirect(reqwest::redirect::Policy::none());
                }
                Ok(builder.build()?)
            }
        }
    }

    #[inline]
    fn socket_path(&self) -> Result<&str> {
        self.socket_path
            .as_deref()
            .filter(|path| !path.is_empty())
            .ok_or_else(|| {
                Error::Io(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "missing socket path".to_owned(),
                ))
            })
    }

    fn client(&self) -> Result<&reqwest::Client> {
        self.client.as_ref().ok_or_else(|| {
            let msg = self.client_error.as_deref().unwrap_or("http client is not initialized");
            Error::FailedResponse(msg.to_owned())
        })
    }

    fn generate_request_url(&self, suffix_url: &str) -> Result<String> {
        let suffix_url = suffix_url.trim_start_matches('/');
        match self.protocol {
            Protocol::Http => {
                if let Some(host) = self.external_host.as_ref() {
                    let port = self.external_port.unwrap_or(9090);
                    Ok(format!("http://{host}:{port}/{suffix_url}"))
                } else {
                    Err(Error::MissingPathParameter("external_host".into()))
                }
            }
            Protocol::LocalSocket => Ok(format!("http://localhost/{suffix_url}")),
        }
    }

    fn generate_req_headers(&self) -> Result<HeaderMap<HeaderValue>> {
        let mut headers = HeaderMap::new();
        headers.insert(HOST, HeaderValue::from_static("localhost"));
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        if matches!(self.protocol, Protocol::Http)
            && let Some(secret) = &self.secret
        {
            let auth_value = HeaderValue::from_str(&format!("Bearer {secret}"))?;
            headers.insert(AUTHORIZATION, auth_value);
        }
        Ok(headers)
    }

    pub fn build_request(&self, method: Method, suffix_url: &str) -> Result<RequestBuilder> {
        let url = self.generate_request_url(suffix_url)?;
        let headers = self.generate_req_headers()?;
        let client = self.client()?;
        let request = match method {
            Method::POST => client.post(url),
            Method::GET => client.get(url),
            Method::PUT => client.put(url),
            Method::PATCH => client.patch(url),
            Method::DELETE => client.delete(url),
            _ => {
                let method_str = method.as_str().to_owned();
                log::error!("method not supported: {method_str}");
                return Err(Error::MethodNotSupported(method_str));
            }
        };
        Ok(request.headers(headers).timeout(self.request_timeout))
    }

    fn get_websocket_url(&self, suffix_url: &str, raw_query: Option<&str>) -> Result<String> {
        let suffix_url = suffix_url.trim_start_matches('/');
        match self.protocol {
            Protocol::Http => {
                let Some(host) = self.external_host.as_ref() else {
                    return Err(Error::MissingPathParameter("external_host".into()));
                };
                let port = self.external_port.unwrap_or(9090);
                let secret = self.secret.as_deref().unwrap_or_default();
                let secret = encode_segment(secret);
                let mut ws_url = format!("ws://{host}:{port}/{suffix_url}?token={secret}");
                if let Some(query) = raw_query.filter(|q| !q.is_empty()) {
                    ws_url.push('&');
                    ws_url.push_str(query);
                }
                Ok(ws_url)
            }
            Protocol::LocalSocket => {
                let mut ws_url = format!("ws://localhost/{suffix_url}");
                if let Some(query) = raw_query.filter(|q| !q.is_empty()) {
                    ws_url.push('?');
                    ws_url.push_str(query);
                }
                Ok(ws_url)
            }
        }
    }
}

pub struct Mihomo {
    ctx: ArcSwap<MihomoContext>,
    pub connection_manager: ConnectionManager,
}

impl Mihomo {
    /// Creates a client configured for a local socket (named pipe on Windows, Unix socket on Unix).
    ///
    /// Construction is infallible: if `socket_path` is empty or the underlying HTTP client cannot
    /// be initialized yet, requests return an error until [`Self::update_socket_path`] succeeds.
    pub fn new(socket_path: String) -> Self {
        let (client, client_error) = match MihomoContext::build_client(&Protocol::LocalSocket, Some(&socket_path)) {
            Ok(client) => (Some(client), None),
            Err(err) => {
                log::warn!("failed to initialize mihomo client for socket '{socket_path}': {err}");
                (None, Some(err.to_string()))
            }
        };
        let ctx = MihomoContext {
            protocol: Protocol::LocalSocket,
            external_host: None,
            external_port: None,
            secret: None,
            socket_path: Some(socket_path),
            request_timeout: DEFAULT_REQUEST_TIMEOUT,
            client,
            client_error,
        };
        Self::from_context(ctx)
    }

    pub fn from_context(ctx: MihomoContext) -> Self {
        Self {
            ctx: ArcSwap::from_pointee(ctx),
            connection_manager: ConnectionManager::default(),
        }
    }

    pub fn load_ctx(&self) -> Guard<Arc<MihomoContext>> {
        self.ctx.load()
    }

    fn update_ctx(&self, mut f: impl FnMut(&mut MihomoContext)) {
        self.ctx.rcu(|current| {
            let mut new_ctx = (**current).clone();
            f(&mut new_ctx);
            Arc::new(new_ctx)
        });
    }

    fn try_update_ctx(&self, mut f: impl FnMut(&mut MihomoContext) -> Result<()>) -> Result<()> {
        loop {
            let current = self.ctx.load_full();
            let mut new_ctx = (*current).clone();
            f(&mut new_ctx)?;
            let prev = self.ctx.compare_and_swap(&current, Arc::new(new_ctx));
            if Arc::ptr_eq(&prev, &current) {
                return Ok(());
            }
        }
    }
}

impl Mihomo {
    pub fn update_protocol(&self, protocol: Protocol) -> Result<()> {
        self.try_update_ctx(|ctx| {
            ctx.protocol = protocol;
            ctx.client = Some(MihomoContext::build_client(&ctx.protocol, ctx.socket_path.as_deref())?);
            ctx.client_error = None;
            Ok(())
        })
    }

    pub fn update_external_host(&self, host: Option<&str>) {
        self.update_ctx(|ctx| ctx.external_host = host.map(Into::into));
    }

    pub fn update_external_port(&self, port: Option<u16>) {
        self.update_ctx(|ctx| ctx.external_port = port);
    }

    pub fn update_secret(&self, secret: Option<&str>) {
        self.update_ctx(|ctx| ctx.secret = secret.map(Into::into));
    }

    pub fn update_socket_path<S: Into<String>>(&self, socket_path: S) -> Result<()> {
        let path = socket_path.into();
        self.try_update_ctx(|ctx| {
            let client = MihomoContext::build_client(&ctx.protocol, Some(&path))?;
            ctx.socket_path = Some(path.clone());
            ctx.client = Some(client);
            ctx.client_error = None;
            Ok(())
        })
    }

    async fn open_websocket(&self, suffix_url: &str, raw_query: Option<&str>) -> Result<(WsConnectionId, WsStream)> {
        let ctx = self.load_ctx();
        let id = Uuid::new_v4();
        let url = ctx.get_websocket_url(suffix_url, raw_query)?;
        let protocol = ctx.protocol;
        let socket_path = match protocol {
            Protocol::LocalSocket => Some(ctx.socket_path()?.to_owned()),
            Protocol::Http => None,
        };
        drop(ctx);

        log::debug!("connecting to websocket, id: {id}");
        let ws_stream = match protocol {
            Protocol::Http => {
                let request = url.into_client_request()?;
                let (stream, _) = connect_async(request).await?;
                WsStream::from(stream)
            }
            Protocol::LocalSocket => {
                let path = socket_path.as_deref().unwrap_or_default();
                log::trace!("starting connect to websocket by using local socket: {path}");
                let stream = connect_to_socket(path).await?;
                let request = url.into_client_request()?;
                let (ws_stream, _) = client_async(request, stream).await?;
                WsStream::from(ws_stream)
            }
        };
        Ok((id, ws_stream))
    }

    fn register_ws(&self, id: WsConnectionId, ws_stream: WsStream) -> (WsReadKind, oneshot::Receiver<()>) {
        let (writer, reader) = ws_stream.split();
        let (cancel_tx, cancel_rx) = oneshot::channel();
        self.connection_manager
            .insert_writer(id, Arc::new(tokio::sync::Mutex::new(writer)), cancel_tx);
        (reader, cancel_rx)
    }

    /// Opens a cancellable WebSocket subscription returning decoded JSON frames.
    ///
    /// Accepts endpoints with optional query strings such as `"/logs?level=info"`,
    /// `"/connections"`, `"/memory"`, or `"/traffic"`. Dropping the returned receiver
    /// cancels the background reader and closes the underlying WebSocket connection.
    pub async fn stream<T: serde::de::DeserializeOwned + Send + 'static>(
        &self,
        endpoint: &str,
    ) -> Result<mpsc::Receiver<T>> {
        let (path, raw_query) = split_endpoint(endpoint);
        let (id, ws_stream) = self.open_websocket(path, raw_query).await?;
        let (reader, cancel_rx) = self.register_ws(id, ws_stream);
        let (tx, rx) = mpsc::channel(STREAM_CHANNEL_CAPACITY);
        spawn_ws_json_stream(self.connection_manager.clone(), id, reader, cancel_rx, tx);
        Ok(rx)
    }

    /// Connects a WebSocket with a text callback. Returning `false` from `on_message` cancels the stream.
    pub async fn connect<F>(
        &self,
        suffix_url: &str,
        queries: Option<Vec<(&str, &str)>>,
        on_message: F,
    ) -> Result<WsConnectionId>
    where
        F: Fn(&str) -> bool + Send + 'static,
    {
        let raw_query = format_queries(queries.as_deref());
        let (id, ws_stream) = self.open_websocket(suffix_url, raw_query.as_deref()).await?;
        let (reader, cancel_rx) = self.register_ws(id, ws_stream);
        spawn_ws_reader(self.connection_manager.clone(), id, reader, cancel_rx, on_message);
        Ok(id)
    }

    /// Closes a managed WebSocket connection, optionally force-cancelling after `force_timeout` ms.
    pub async fn disconnect(&self, id: WsConnectionId, force_timeout: Option<u64>) -> Result<()> {
        log::debug!("disconnecting connection: {id}");
        {
            // Clone the writer out so no map guard is held across await.
            let Some(writer) = self.connection_manager.get_writer(&id) else {
                log::debug!("connection not found: {id}");
                return Err(Error::ConnectionNotFound(id));
            };

            let close_message = Message::Close(Some(ProtocolCloseFrame {
                code: 1000.into(),
                reason: "Disconnected by client".into(),
            }));

            let _ = writer.lock().await.send(close_message).await;
        }

        if let Some(timeout) = force_timeout {
            log::trace!("force close after wait {timeout}ms");
            tokio::time::sleep(Duration::from_millis(timeout)).await;
            if self.connection_manager.contains_writer(&id) {
                log::debug!("ws not received close message, force close");
                self.connection_manager.cancel(&id);
            }
        }

        Ok(())
    }

    /// Cancels and removes all managed WebSocket connections.
    #[allow(clippy::unnecessary_wraps)] // Preserves Result<()> signature expected by backend callers.
    pub fn clear_all_ws_connections(&self) -> Result<()> {
        log::debug!("clearing all websocket connections");
        self.connection_manager.clear_all();
        Ok(())
    }

    // ------------------------------------------------------
    // |                  WebSocket APIs                    |
    // ------------------------------------------------------

    /// Subscribes to `/traffic` WebSocket text frames.
    pub async fn ws_traffic<F>(&self, on_message: F) -> Result<WsConnectionId>
    where
        F: Fn(&str) + Send + 'static,
    {
        self.connect("/traffic", None, move |text| {
            on_message(text);
            true
        })
        .await
    }

    /// Subscribes to `/memory` WebSocket frames as UTF-8 JSON bytes.
    pub async fn ws_memory<F>(&self, on_message: F) -> Result<WsConnectionId>
    where
        F: Fn(Vec<u8>) + Send + 'static,
    {
        self.connect("/memory", None, move |text| {
            on_message(format_json_or_string(text).into_bytes());
            true
        })
        .await
    }

    /// Subscribes to `/connections` WebSocket frames as UTF-8 JSON bytes.
    pub async fn ws_connections<F>(&self, on_message: F) -> Result<WsConnectionId>
    where
        F: Fn(Vec<u8>) + Send + 'static,
    {
        self.connect("/connections", None, move |text| {
            on_message(format_json_or_string(text).into_bytes());
            true
        })
        .await
    }

    /// Subscribes to `/connections` and invokes `on_message` with the active connection count.
    pub async fn ws_connections_count<F>(&self, on_message: F) -> Result<WsConnectionId>
    where
        F: Fn(usize) + Send + 'static,
    {
        self.connect("/connections", None, move |text| {
            if let Some(count) = connections_count_from_text(text) {
                on_message(count);
            }
            true
        })
        .await
    }

    /// Subscribes to `/logs` WebSocket frames at the requested level as UTF-8 JSON bytes.
    pub async fn ws_logs<F>(&self, level: LogLevel, on_message: F) -> Result<WsConnectionId>
    where
        F: Fn(Vec<u8>) + Send + 'static,
    {
        let level = level.to_string();
        self.connect("/logs", Some(vec![("level", level.as_str())]), move |text| {
            on_message(format_json_or_string(text).into_bytes());
            true
        })
        .await
    }

    // ------------------------------------------------------
    // |                    REST APIs                       |
    // ------------------------------------------------------

    fn request(&self, method: Method, suffix_url: &str) -> Result<RequestBuilder> {
        self.load_ctx().build_request(method, suffix_url)
    }

    pub async fn get_version(&self) -> Result<MihomoVersion> {
        let response = self.request(Method::GET, "/version")?.send_controller().await?;
        let response = expect_success(response, || "get mihomo version failed".to_owned()).await?;
        Ok(response.json::<MihomoVersion>().await?)
    }

    pub async fn flush_fakeip(&self) -> Result<()> {
        let response = self
            .request(Method::POST, "/cache/fakeip/flush")?
            .send_controller()
            .await?;
        expect_success(response, || "flush fakeip cache failed".to_owned()).await?;
        Ok(())
    }

    pub async fn flush_dns(&self) -> Result<()> {
        let response = self
            .request(Method::POST, "/cache/dns/flush")?
            .send_controller()
            .await?;
        expect_success(response, || "flush dns cache failed".to_owned()).await?;
        Ok(())
    }

    pub async fn get_connections(&self) -> Result<Connections> {
        let response = self.request(Method::GET, "/connections")?.send_controller().await?;
        let response = expect_success(response, || "get all connections failed".to_owned()).await?;
        Ok(response.json::<Connections>().await?)
    }

    pub async fn close_all_connections(&self) -> Result<()> {
        let response = self.request(Method::DELETE, "/connections")?.send_controller().await?;
        expect_success(response, || "close all connections failed".to_owned()).await?;
        Ok(())
    }

    pub async fn close_connection(&self, connection_id: &str) -> Result<()> {
        let response = self
            .request(Method::DELETE, &format!("/connections/{connection_id}"))?
            .send_controller()
            .await?;
        expect_success(response, || "close connection failed".to_owned()).await?;
        Ok(())
    }

    pub async fn get_groups(&self) -> Result<Groups> {
        let response = self.request(Method::GET, "/group")?.send_controller().await?;
        let response = expect_success(response, || "get all groups failed".to_owned()).await?;
        Ok(response.json::<Groups>().await?)
    }

    pub async fn get_group_by_name(&self, group_name: &str) -> Result<Proxy> {
        let group_name_encode = encode_segment(group_name);
        let response = self
            .request(Method::GET, &format!("/group/{group_name_encode}"))?
            .send_controller()
            .await?;
        let response = expect_success(response, || format!("get group[{group_name}] failed")).await?;
        Ok(response.json::<Proxy>().await?)
    }

    pub async fn delay_group(&self, group_name: &str, test_url: &str, timeout: u32) -> Result<HashMap<String, u32>> {
        let group_name_encode = encode_segment(group_name);
        let timeout_str = timeout.to_string();
        let req_timeout = Duration::from_millis(u64::from(timeout)) + DEFAULT_REQUEST_TIMEOUT;
        let response = self
            .request(Method::GET, &format!("/group/{group_name_encode}/delay"))?
            .query(&[("url", test_url), ("timeout", timeout_str.as_str())])
            .timeout(req_timeout)
            .send_controller()
            .await?;
        let response = expect_success(response, || format!("delay group[{group_name}] failed")).await?;
        Ok(response.json::<HashMap<String, u32>>().await?)
    }

    pub async fn get_proxy_providers(&self) -> Result<ProxyProviders> {
        let response = self
            .request(Method::GET, "/providers/proxies")?
            .send_controller()
            .await?;
        let response = expect_success(response, || "get all proxy providers failed".to_owned()).await?;
        Ok(response.json::<ProxyProviders>().await?)
    }

    pub async fn get_proxy_provider_by_name(&self, provider_name: &str) -> Result<ProxyProvider> {
        let provider_name_encode = encode_segment(provider_name);
        let response = self
            .request(Method::GET, &format!("/providers/proxies/{provider_name_encode}"))?
            .send_controller()
            .await?;
        let response = expect_success(response, || format!("get proxy provider[{provider_name}] failed")).await?;
        Ok(response.json::<ProxyProvider>().await?)
    }

    pub async fn update_proxy_provider(&self, provider_name: &str) -> Result<()> {
        let provider_name_encode = encode_segment(provider_name);
        let response = self
            .request(Method::PUT, &format!("/providers/proxies/{provider_name_encode}"))?
            .timeout(PROVIDER_UPDATE_TIMEOUT)
            .send_controller()
            .await?;
        expect_success(response, || format!("update proxy provider[{provider_name}] failed")).await?;
        Ok(())
    }

    pub async fn healthcheck_proxy_provider(&self, provider_name: &str) -> Result<()> {
        let provider_name_encode = encode_segment(provider_name);
        let response = self
            .request(
                Method::GET,
                &format!("/providers/proxies/{provider_name_encode}/healthcheck"),
            )?
            .timeout(LONG_OPERATION_TIMEOUT)
            .send_controller()
            .await?;
        expect_success(response, || {
            format!("healthcheck proxy provider[{provider_name}] failed")
        })
        .await?;
        Ok(())
    }

    pub async fn healthcheck_node_in_provider(
        &self,
        provider_name: &str,
        proxy_name: &str,
        test_url: &str,
        timeout: u32,
    ) -> Result<ProxyDelay> {
        let provider_name_encode = encode_segment(provider_name);
        let proxy_name_encode = encode_segment(proxy_name);
        let suffix_url = format!("/providers/proxies/{provider_name_encode}/{proxy_name_encode}/healthcheck");
        let timeout_str = timeout.to_string();
        let req_timeout = Duration::from_millis(u64::from(timeout)) + DEFAULT_REQUEST_TIMEOUT;
        let response = self
            .request(Method::GET, &suffix_url)?
            .query(&[("url", test_url), ("timeout", timeout_str.as_str())])
            .timeout(req_timeout)
            .send_controller()
            .await?;
        parse_delay_response(
            response,
            || format!("healthcheck node[{proxy_name}] failed"),
            &format!("healthcheck node[{proxy_name}]"),
        )
        .await
    }

    pub async fn get_proxies(&self) -> Result<Proxies> {
        let response = self.request(Method::GET, "/proxies")?.send_controller().await?;
        let response = expect_success(response, || "get all proxies failed".to_owned()).await?;
        Ok(response.json::<Proxies>().await?)
    }

    pub async fn get_proxy_by_name(&self, proxy_name: &str) -> Result<Proxy> {
        let proxy_name_encode = encode_segment(proxy_name);
        let response = self
            .request(Method::GET, &format!("/proxies/{proxy_name_encode}"))?
            .send_controller()
            .await?;
        let response = expect_success(response, || format!("get proxy[{proxy_name}] failed")).await?;
        Ok(response.json::<Proxy>().await?)
    }

    pub async fn select_node_for_group(&self, group_name: &str, node: &str) -> Result<()> {
        let group_name_encode = encode_segment(group_name);
        let body = json!({ "name": node });
        let response = self
            .request(Method::PUT, &format!("/proxies/{group_name_encode}"))?
            .json(&body)
            .send_controller()
            .await?;
        expect_success(response, || {
            format!("select node[{node}] for group[{group_name}] failed")
        })
        .await?;
        Ok(())
    }

    pub async fn unfixed_proxy(&self, group_name: &str) -> Result<()> {
        let group_name_encode = encode_segment(group_name);
        let response = self
            .request(Method::DELETE, &format!("/proxies/{group_name_encode}"))?
            .send_controller()
            .await?;
        expect_success(response, || format!("unfixed group[{group_name}] failed")).await?;
        Ok(())
    }

    pub async fn delay_proxy_by_name(&self, proxy_name: &str, test_url: &str, timeout: u32) -> Result<ProxyDelay> {
        let proxy_name_encode = encode_segment(proxy_name);
        let timeout_str = timeout.to_string();
        let req_timeout = Duration::from_millis(u64::from(timeout)) + DEFAULT_REQUEST_TIMEOUT;
        let response = self
            .request(Method::GET, &format!("/proxies/{proxy_name_encode}/delay"))?
            .query(&[("timeout", timeout_str.as_str()), ("url", test_url)])
            .timeout(req_timeout)
            .send_controller()
            .await?;
        parse_delay_response(
            response,
            || format!("delay proxy[{proxy_name}] failed"),
            &format!("delay proxy[{proxy_name}]"),
        )
        .await
    }

    pub async fn get_rules(&self) -> Result<Rules> {
        let mut rules = Vec::new();
        self.read_rules(|rule| {
            rules.push(rule.into());
            Ok::<_, Error>(())
        })
        .await?;
        Ok(Rules { rules })
    }

    /// Passes each rule to `visit` in order while the response downloads, without ever holding the whole list.
    ///
    /// A failure can follow rules that were already visited, so publish what `visit` built only on success.
    pub async fn read_rules<E, F>(&self, mut visit: F) -> std::result::Result<(), E>
    where
        E: From<Error>,
        F: FnMut(RuleRef<'_>) -> std::result::Result<(), E> + Send,
    {
        let response = self
            .request(Method::GET, "/rules")?
            .send_controller()
            .await
            .map_err(Error::from)?;
        let mut response = expect_success(response, || "get all rules failed".to_owned()).await?;
        let mut decoder = RuleDecoder::default();
        while let Some(chunk) = response.chunk().await.map_err(Error::from)? {
            decoder.push(&chunk, &mut visit)?;
        }
        decoder.finish(&mut visit)
    }

    pub async fn get_rule_providers(&self) -> Result<RuleProviders> {
        let response = self.request(Method::GET, "/providers/rules")?.send_controller().await?;
        let response = expect_success(response, || "get all rule providers failed".to_owned()).await?;
        Ok(response.json::<RuleProviders>().await?)
    }

    pub async fn update_rule_provider(&self, provider_name: &str) -> Result<()> {
        let provider_name_encode = encode_segment(provider_name);
        let response = self
            .request(Method::PUT, &format!("/providers/rules/{provider_name_encode}"))?
            .timeout(PROVIDER_UPDATE_TIMEOUT)
            .send_controller()
            .await?;
        expect_success(response, || format!("update rule provider[{provider_name}] failed")).await?;
        Ok(())
    }

    pub async fn get_base_config(&self) -> Result<BaseConfig> {
        let response = self.request(Method::GET, "/configs")?.send_controller().await?;
        let response = expect_success(response, || "get base config failed".to_owned()).await?;
        Ok(response.json::<BaseConfig>().await?)
    }

    pub async fn reload_config(&self, force: bool, config_path: &str) -> Result<()> {
        let response = self
            .request(Method::PUT, "/configs")?
            .timeout(LONG_OPERATION_TIMEOUT)
            .query(&[("force", force)])
            .json(&json!({ "path": config_path }))
            .send_controller()
            .await?;
        expect_success(response, || "reload base config failed".to_owned()).await?;
        Ok(())
    }

    pub async fn patch_base_config<D: serde::Serialize + Sync>(&self, data: &D) -> Result<()> {
        let response = self
            .request(Method::PATCH, "/configs")?
            .json(data)
            .send_controller()
            .await?;
        expect_success(response, || "patch base config failed".to_owned()).await?;
        Ok(())
    }

    pub async fn update_geo(&self) -> Result<()> {
        let response = self
            .request(Method::POST, "/configs/geo")?
            .timeout(LONG_OPERATION_TIMEOUT)
            .send_controller()
            .await?;
        expect_success(response, || "update geo database failed".to_owned()).await?;
        Ok(())
    }

    pub async fn restart(&self) -> Result<()> {
        let response = self.request(Method::POST, "/restart")?.send_controller().await?;
        expect_success(response, || "restart core failed".to_owned()).await?;
        Ok(())
    }

    pub async fn upgrade_core(&self, channel: CoreUpdaterChannel, force: bool) -> Result<()> {
        let response = self
            .request(Method::POST, "/upgrade")?
            .timeout(DOWNLOAD_FILE_TIMEOUT)
            .query(&[("channel", channel.to_string()), ("force", force.to_string())])
            .send_controller()
            .await?;
        if !response.status().is_success() {
            let err_msg = response.json::<ErrorResponse>().await.map_or_else(
                |e| format!("upgrade core failed, {e}"),
                |err_res| {
                    let msg = err_res.message;
                    if msg.to_lowercase().contains("already using latest version") {
                        "already using latest version".to_owned()
                    } else {
                        msg
                    }
                },
            );
            return Err(Error::FailedResponse(err_msg));
        }
        Ok(())
    }

    pub async fn upgrade_ui(&self) -> Result<()> {
        let response = self
            .request(Method::POST, "/upgrade/ui")?
            .timeout(DOWNLOAD_FILE_TIMEOUT)
            .send_controller()
            .await?;
        expect_success(response, || "upgrade ui failed".to_owned()).await?;
        Ok(())
    }

    pub async fn upgrade_geo(&self) -> Result<()> {
        let response = self
            .request(Method::POST, "/upgrade/geo")?
            .timeout(DOWNLOAD_FILE_TIMEOUT)
            .send_controller()
            .await?;
        expect_success(response, || "upgrade geo database failed".to_owned()).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{
        connections_count_from_text, format_json_or_string, format_queries, split_endpoint, websocket_message_to_text,
    };
    use tokio_tungstenite::tungstenite::Message;

    #[cfg(windows)]
    #[tokio::test]
    async fn reads_rules_when_a_busy_pipe_instance_becomes_available() -> Result<(), Box<dyn std::error::Error>> {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        use tokio::net::windows::named_pipe::{ClientOptions, ServerOptions};

        let name = format!(r"\\.\pipe\phoenix-test-{}", uuid::Uuid::new_v4());
        let app = super::Mihomo::new(name.clone());
        let first = ServerOptions::new().first_pipe_instance(true).create(&name)?;
        let _occupied = ClientOptions::new().open(&name)?;
        first.connect().await?;

        let serve = async {
            tokio::time::sleep(std::time::Duration::from_millis(15)).await;
            let mut second = ServerOptions::new().create(&name)?;
            second.connect().await?;
            let mut request = [0_u8; 1024];
            let len = second.read(&mut request).await?;
            assert!(request[..len].starts_with(b"GET /rules "));
            second
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 12\r\nConnection: close\r\n\r\n{\"rules\":[]}")
                .await?;
            Ok::<_, std::io::Error>(second)
        };
        let (rules, _server) = tokio::time::timeout(std::time::Duration::from_secs(3), async {
            tokio::try_join!(app.get_rules(), async { serve.await.map_err(super::Error::from) })
        })
        .await??;
        assert!(rules.rules.is_empty());
        Ok(())
    }

    #[test]
    fn split_endpoint_parses_path_and_query() {
        assert_eq!(split_endpoint("/logs?level=info"), ("/logs", Some("level=info")));
        assert_eq!(split_endpoint("/connections"), ("/connections", None));
        assert_eq!(split_endpoint("/memory?"), ("/memory", None));
    }

    #[test]
    fn format_queries_joins_pairs() {
        assert_eq!(format_queries(None), None);
        assert_eq!(format_queries(Some(&[])), None);
        assert_eq!(
            format_queries(Some(&[("level", "info"), ("format", "json")])),
            Some("level=info&format=json".to_owned())
        );
    }

    #[test]
    fn format_json_or_string_preserves_valid_json() {
        assert_eq!(format_json_or_string(r#"{"up":1,"down":2}"#), r#"{"up":1,"down":2}"#);
        assert_eq!(
            serde_json::from_str::<String>(&format_json_or_string("plain error"))
                .ok()
                .as_deref(),
            Some("plain error")
        );
    }

    #[test]
    fn websocket_message_handles_text_close_and_error() {
        assert_eq!(
            websocket_message_to_text(Ok(Message::Text(r#"{"ok":true}"#.into()))),
            (Some(r#"{"ok":true}"#.to_owned()), false)
        );
        assert_eq!(websocket_message_to_text(Ok(Message::Close(None))), (None, true));
        let (body, closed) = websocket_message_to_text(Err(tokio_tungstenite::tungstenite::Error::ConnectionClosed));
        assert!(closed);
        assert!(body.is_some());
    }

    #[test]
    fn connections_count_handles_present_null_and_invalid_payloads() {
        assert_eq!(
            connections_count_from_text(r#"{"connections":[{"id":"a"},{"id":"b"}]}"#),
            Some(2)
        );
        assert_eq!(connections_count_from_text(r#"{"connections":null}"#), Some(0));
        assert_eq!(connections_count_from_text("not json"), None);
    }
}
