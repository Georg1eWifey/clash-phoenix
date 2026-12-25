use super::resolve;
use crate::{
    config::{Config, DEFAULT_PAC, IVerge, MixedPort},
    core::lightweight,
    process::AsyncHandler,
    utils::{dirs, window_manager::WindowManager},
};
use anyhow::{Context as _, Result, bail};
use hyper::{
    Request, Response, StatusCode,
    header::{CACHE_CONTROL, CONTENT_TYPE, HeaderValue},
    server::conn::http1,
    service::service_fn,
};
use hyper_util::{
    rt::{TokioIo, TokioTimer},
    server::graceful::GracefulShutdown,
};
use parking_lot::Mutex;
use phoenix_logging::{Type, logging};
use reqwest::ClientBuilder;
use serde::{Deserialize, Serialize};
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::sync::oneshot;

const INSTANCE_TOKEN_HEADER: &str = "x-instance-token";
/// A client that never finishes its request must not hold a connection open for good.
const HEADER_READ_TIMEOUT: Duration = Duration::from_secs(10);
pub(crate) const INSTANCE_RECORD_FILE: &str = "singleton-instance.json";
pub(crate) const INSTANCE_LOCK_FILE: &str = "singleton-instance.lock";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct InstanceRecord {
    port: u16,
    token: String,
}

static SHUTDOWN_SENDER: OnceLock<Mutex<Option<oneshot::Sender<()>>>> = OnceLock::new();
static EMBEDDED_PORT: OnceLock<u16> = OnceLock::new();
static INSTANCE_LOCK: OnceLock<std::fs::File> = OnceLock::new();
const PAC_INITIAL_AVAILABLE: bool = false;
static PAC_AVAILABLE: AtomicBool = AtomicBool::new(PAC_INITIAL_AVAILABLE);
static COMMANDS_READY: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SingletonDisposition {
    Primary,
    Secondary,
}

pub async fn check_singleton() -> Result<SingletonDisposition> {
    let record_path = instance_record_path().context("failed to resolve singleton instance record path")?;
    let lock = open_instance_lock(&record_path.with_file_name(INSTANCE_LOCK_FILE))
        .context("failed to initialize singleton lock")?;
    if !try_lock_instance(&lock).context("failed to acquire singleton lock")? {
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        use phoenix_task::retry::{RetryError, RetryPolicy, retry};
        let secondary = retry(
            RetryPolicy::fixed(
                std::num::NonZeroUsize::MIN.saturating_add(400),
                Duration::from_millis(50),
            ),
            |_| async {
                if std::time::Instant::now() >= deadline {
                    return Err(RetryError::Stop(anyhow::anyhow!("another app instance is starting")));
                }
                // A restarting primary releases the lock after spawning us, with its server down.
                if try_lock_instance(&lock)
                    .context("failed to acquire singleton lock")
                    .map_err(RetryError::Stop)?
                {
                    return Ok(false);
                }
                if let Ok(record) = read_instance_record(&record_path)
                    && notify_existing_instance(&record).await
                {
                    return Ok(true);
                }
                Err(RetryError::Retry(anyhow::anyhow!("another app instance is starting")))
            },
        )
        .await?;
        if secondary {
            return Ok(SingletonDisposition::Secondary);
        }
    }

    let preferred = read_instance_record(&record_path).ok().map(|record| record.port);
    let listener = bind_primary_listener(preferred)
        .await
        .context("failed to reserve embedded server port")?;
    let port = listener
        .local_addr()
        .context("failed to read embedded server address")?
        .port();
    let record = InstanceRecord {
        port,
        token: random_token().context("failed to generate singleton instance token")?,
    };
    write_instance_record(&record_path, &record).context("failed to persist singleton instance record")?;
    INSTANCE_LOCK
        .set(lock)
        .map_err(|_| anyhow::anyhow!("singleton lock is already initialized"))?;
    let _ = EMBEDDED_PORT.set(port);
    start_embedded_server(listener, record.token);
    Ok(SingletonDisposition::Primary)
}

async fn bind_primary_listener(preferred: Option<u16>) -> Result<tokio::net::TcpListener> {
    let preferred_port = preferred.unwrap_or(0);
    match tokio::net::TcpListener::bind(std::net::SocketAddrV4::new(
        std::net::Ipv4Addr::LOCALHOST,
        preferred_port,
    ))
    .await
    {
        Ok(listener) => Ok(listener),
        Err(_) if preferred.is_some() => {
            Ok(tokio::net::TcpListener::bind(std::net::SocketAddrV4::new(std::net::Ipv4Addr::LOCALHOST, 0)).await?)
        }
        Err(error) => Err(error.into()),
    }
}

async fn notify_existing_instance(record: &InstanceRecord) -> bool {
    let client = match ClientBuilder::new()
        .no_proxy()
        .timeout(Duration::from_millis(500))
        .build()
    {
        Ok(client) => client,
        Err(_) => return false,
    };
    #[cfg(not(target_os = "macos"))]
    let request = if let Some(arg) = std::env::args().nth(1).as_deref() {
        if arg.starts_with("clash:") || arg.starts_with("clash-verge:") || arg.starts_with("clash-phoenix:") {
            client
                .get(format!("http://127.0.0.1:{}/commands/scheme", record.port))
                .query(&[("param", arg)])
        } else {
            client.get(format!("http://127.0.0.1:{}/commands/visible", record.port))
        }
    } else {
        client.get(format!("http://127.0.0.1:{}/commands/visible", record.port))
    };
    #[cfg(target_os = "macos")]
    let request = client.get(format!("http://127.0.0.1:{}/commands/visible", record.port));

    request
        .header(INSTANCE_TOKEN_HEADER, &record.token)
        .send()
        .await
        .is_ok_and(|response| response.status().is_success())
}

fn reply(status: StatusCode, content_type: &'static str, body: impl Into<String>) -> Response<String> {
    let mut response = Response::new(body.into());
    *response.status_mut() = status;
    response
        .headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static(content_type));
    response
}

fn text(status: StatusCode, body: &str) -> Response<String> {
    reply(status, "text/plain; charset=utf-8", body)
}

fn show_window() -> Response<String> {
    if !COMMANDS_READY.load(Ordering::Acquire) {
        return text(StatusCode::SERVICE_UNAVAILABLE, "starting");
    }
    // Keep blocking UI calls off HTTP workers.
    AsyncHandler::spawn_blocking(|| {
        AsyncHandler::block_on(async {
            logging!(
                info,
                Type::Window,
                "Restoring the application window from a secondary instance"
            );
            if !lightweight::exit_lightweight_mode().await {
                WindowManager::show_main_window().await;
            }
        });
    });
    text(StatusCode::OK, "ok")
}

fn open_scheme(query: &str) -> Response<String> {
    let Some((_, param)) = url::form_urlencoded::parse(query.as_bytes()).find(|(key, _)| key == "param") else {
        return text(StatusCode::BAD_REQUEST, "Invalid query string");
    };
    if !COMMANDS_READY.load(Ordering::Acquire) {
        return text(StatusCode::SERVICE_UNAVAILABLE, "starting");
    }
    let param = param.into_owned();
    AsyncHandler::spawn(|| async move {
        resolve::resolve_scheme(&param).await;
    });
    text(StatusCode::OK, "ok")
}

async fn serve_pac() -> Response<String> {
    if !PAC_AVAILABLE.load(Ordering::Acquire) {
        return text(StatusCode::SERVICE_UNAVAILABLE, "PAC endpoint is inactive");
    }
    // Browsers fetch the script as soon as the system proxy points here, before the settings that
    // changed it are committed. The draft port also avoids per-request Core queries.
    let verge = Config::verge().await.latest_arc();
    let script = pac_script(&verge, MixedPort::desired().await);
    let mut response = reply(StatusCode::OK, "application/x-ns-proxy-autoconfig", script);
    response
        .headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    response
}

/// Only another instance holds the token. Browsers fetch the PAC script without it.
async fn respond<B: Send>(request: Request<B>, token: &str) -> Response<String> {
    let authorized = request
        .headers()
        .get(INSTANCE_TOKEN_HEADER)
        .is_some_and(|provided| provided == token);
    match request.uri().path() {
        "/commands/visible" if authorized => show_window(),
        "/commands/scheme" if authorized => open_scheme(request.uri().query().unwrap_or_default()),
        "/commands/pac" => serve_pac().await,
        _ => text(StatusCode::NOT_FOUND, ""),
    }
}

fn start_embedded_server(listener: tokio::net::TcpListener, token: String) {
    let (shutdown_tx, shutdown_rx) = oneshot::channel();
    let _ = SHUTDOWN_SENDER.set(Mutex::new(Some(shutdown_tx)));
    AsyncHandler::spawn(move || serve(listener, token.into(), HEADER_READ_TIMEOUT, shutdown_rx));
}

/// Serves until shutdown is requested, then lets open requests finish.
async fn serve(
    listener: tokio::net::TcpListener,
    token: Arc<str>,
    header_read_timeout: Duration,
    mut shutdown: oneshot::Receiver<()>,
) {
    let connections = GracefulShutdown::new();
    let mut http = http1::Builder::new();
    http.timer(TokioTimer::new()).header_read_timeout(header_read_timeout);
    loop {
        let accepted = tokio::select! {
            _ = &mut shutdown => break,
            accepted = listener.accept() => accepted,
        };
        let stream = match accepted {
            Ok((stream, _)) => stream,
            Err(error) => {
                logging!(
                    warn,
                    Type::Window,
                    "embedded server failed to accept a connection: {error}"
                );
                // Running out of handles fails every accept until some are released.
                tokio::time::sleep(Duration::from_secs(1)).await;
                continue;
            }
        };
        let token = Arc::clone(&token);
        let service = service_fn(move |request| {
            let token = Arc::clone(&token);
            async move { Ok::<_, std::convert::Infallible>(respond(request, &token).await) }
        });
        let connection = connections.watch(http.serve_connection(TokioIo::new(stream), service));
        AsyncHandler::spawn(|| async {
            // A client that disconnects early is not a server failure.
            let _ = connection.await;
        });
    }
    drop(listener);
    connections.shutdown().await;
}

pub fn set_pac_available(available: bool) {
    PAC_AVAILABLE.store(available, Ordering::Release);
}

pub fn set_commands_ready() {
    COMMANDS_READY.store(true, Ordering::Release);
}

pub fn embed_server() {
    if EMBEDDED_PORT.get().is_none() {
        logging!(
            error,
            Type::Window,
            "embedded server was not reserved during singleton check"
        );
    }
}

/// This listener always binds IPv4 loopback. The proxy host only belongs
/// inside the served script and may be a different address, including IPv6.
pub(crate) fn pac_url(port: u16) -> String {
    format!("http://127.0.0.1:{port}/commands/pac")
}

fn pac_script(verge: &IVerge, mixed_port: u16) -> String {
    verge
        .pac_file_content
        .as_deref()
        .unwrap_or(DEFAULT_PAC)
        .replace("%mixed-port%", &mixed_port.to_string())
}

/// [`pac_url`] with a mark that follows the script. Windows and browsers keep a script for hours
/// while its address stays the same.
pub(crate) fn versioned_pac_url(port: u16, verge: &IVerge, mixed_port: u16) -> String {
    use std::hash::{DefaultHasher, Hash as _, Hasher as _};
    let mut hasher = DefaultHasher::new();
    pac_script(verge, mixed_port).hash(&mut hasher);
    format!("{}?v={:016x}", pac_url(port), hasher.finish())
}

pub(crate) fn is_pac_url(url: &str, port: u16) -> bool {
    url.split_once('?').map_or(url, |(address, _)| address) == pac_url(port)
}

pub fn embedded_server_port() -> Result<u16> {
    EMBEDDED_PORT
        .get()
        .copied()
        .context("embedded server port is not initialized")
}

pub fn shutdown_embedded_server() {
    logging!(info, Type::Window, "shutting down embedded server");
    if let Some(sender) = SHUTDOWN_SENDER.get()
        && let Some(sender) = sender.lock().take()
    {
        sender.send(()).ok();
    }
}

fn instance_record_path() -> Result<PathBuf> {
    Ok(dirs::preinit_app_data_dir()?.join(INSTANCE_RECORD_FILE))
}

fn open_instance_lock(path: &Path) -> Result<std::fs::File> {
    let parent = path.parent().context("singleton lock has no parent")?;
    std::fs::create_dir_all(parent)?;
    #[cfg(windows)]
    {
        crate::core::owner_identity::open_or_create_current_user_lock(path)
    }

    #[cfg(unix)]
    {
        let mut options = std::fs::OpenOptions::new();
        options.read(true).write(true).create(true);

        use std::os::unix::fs::OpenOptionsExt as _;
        use std::os::unix::fs::PermissionsExt as _;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);

        let file = options.open(path)?;
        let metadata = file.metadata()?;
        if metadata.file_type().is_symlink() || !metadata.is_file() {
            bail!("singleton lock is not an ordinary file");
        }
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        Ok(file)
    }
}

fn try_lock_instance(file: &std::fs::File) -> Result<bool> {
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd as _;
        let result = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if result == 0 {
            return Ok(true);
        }
        let error = std::io::Error::last_os_error();
        if error
            .raw_os_error()
            .is_some_and(|code| code == libc::EWOULDBLOCK || code == libc::EAGAIN)
        {
            return Ok(false);
        }
        Err(error).context("failed to lock singleton file")
    }

    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle as _;
        use windows_sys::Win32::Foundation::{ERROR_LOCK_VIOLATION, GetLastError};
        use windows_sys::Win32::Storage::FileSystem::LockFile;
        let locked = unsafe { LockFile(file.as_raw_handle(), 0, 0, u32::MAX, u32::MAX) };
        if locked != 0 {
            return Ok(true);
        }
        if unsafe { GetLastError() } == ERROR_LOCK_VIOLATION {
            return Ok(false);
        }
        Err(std::io::Error::last_os_error()).context("failed to lock singleton file")
    }
}

fn random_token() -> Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes)?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn read_instance_record(path: &Path) -> Result<InstanceRecord> {
    #[cfg(windows)]
    let mut file = crate::core::owner_identity::open_private_current_user_file(path)?;
    #[cfg(unix)]
    let mut file = {
        use std::os::unix::fs::OpenOptionsExt as _;
        let mut options = std::fs::OpenOptions::new();
        options.read(true).custom_flags(libc::O_NOFOLLOW);
        options.open(path)?
    };
    let metadata = file.metadata()?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        bail!("singleton record is not an ordinary file");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
        if metadata.uid() != unsafe { libc::geteuid() } || metadata.permissions().mode() & 0o777 != 0o600 {
            bail!("singleton record permissions are invalid");
        }
    }
    let mut content = Vec::new();
    file.read_to_end(&mut content)?;
    Ok(serde_json::from_slice(&content)?)
}

fn write_instance_record(path: &Path, record: &InstanceRecord) -> Result<()> {
    let parent = path.parent().context("singleton record has no parent")?;
    std::fs::create_dir_all(parent)?;
    let temporary = path.with_extension(format!("json.tmp-{}-{}", std::process::id(), &random_token()?[..16]));
    #[cfg(windows)]
    let mut file = crate::core::owner_identity::create_private_current_user_file(&temporary)?;
    #[cfg(unix)]
    let mut file = {
        use std::os::unix::fs::OpenOptionsExt as _;
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        options.mode(0o600);
        options.open(&temporary)?
    };
    file.write_all(&serde_json::to_vec(record)?)?;
    file.sync_all()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    drop(file);
    std::fs::rename(&temporary, path).context("failed to replace singleton record")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn commands_need_the_token_and_a_ready_app() -> Result<()> {
        let listener = bind_primary_listener(None).await?;
        let address = listener.local_addr()?;
        assert!(address.ip().is_loopback());
        let (shutdown, stopped) = oneshot::channel();
        let server = tokio::spawn(serve(listener, "secret".into(), HEADER_READ_TIMEOUT, stopped));
        let client = ClientBuilder::new().no_proxy().build()?;

        for (path, token, status, body) in [
            ("visible", None, 404, ""),
            ("visible", Some("wrong"), 404, ""),
            ("visible", Some("secret"), 503, "starting"),
            ("scheme?param=clash%3A%2F%2Fx", None, 404, ""),
            ("scheme?param=clash%3A%2F%2Fx", Some("secret"), 503, "starting"),
            ("scheme?other=1", Some("secret"), 400, "Invalid query string"),
            ("unknown", Some("secret"), 404, ""),
        ] {
            let mut request = client.get(format!("http://{address}/commands/{path}"));
            if let Some(token) = token {
                request = request.header(INSTANCE_TOKEN_HEADER, token);
            }
            let response = request.send().await?;
            assert_eq!(response.status().as_u16(), status, "{path} {token:?}");
            assert_eq!(response.text().await?, body, "{path} {token:?}");
        }

        // Other tests switch the script on and off, but browsers must never need the token.
        let pac = client.get(format!("http://{address}/commands/pac?v=1")).send().await?;
        assert!(matches!(pac.status().as_u16(), 200 | 503));

        // The client keeps its connection open, which must not hold up the shutdown.
        shutdown.send(()).ok();
        tokio::time::timeout(Duration::from_secs(5), server).await??;
        assert!(tokio::net::TcpStream::connect(address).await.is_err());
        Ok(())
    }

    #[tokio::test]
    async fn a_request_that_never_finishes_is_dropped() -> Result<()> {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

        let listener = bind_primary_listener(None).await?;
        let address = listener.local_addr()?;
        let (_shutdown, stopped) = oneshot::channel();
        let server = tokio::spawn(serve(listener, "secret".into(), Duration::from_millis(200), stopped));

        let mut client = tokio::net::TcpStream::connect(address).await?;
        client.write_all(b"GET /commands/pac HTTP/1.1\r\nHost: 127").await?;
        // Ends once the server closes the connection, cleanly or with a reset.
        let mut reply = Vec::new();
        let _ = tokio::time::timeout(Duration::from_secs(5), client.read_to_end(&mut reply))
            .await
            .context("the connection stayed open")?;
        server.abort();
        Ok(())
    }

    #[test]
    fn the_pac_address_follows_the_script_and_its_port() {
        let with = |script: &str| IVerge {
            pac_file_content: Some(script.into()),
            ..IVerge::default()
        };
        let script = with("return 'PROXY 127.0.0.1:%mixed-port%'");
        let url = versioned_pac_url(3333, &script, 7897);

        assert_eq!(url, versioned_pac_url(3333, &script, 7897));
        assert_ne!(url, versioned_pac_url(3333, &script, 7898));
        assert_ne!(url, versioned_pac_url(3333, &with("return 'DIRECT'"), 7897));
        assert!(is_pac_url(&url, 3333));
        assert!(is_pac_url(&pac_url(3333), 3333));
        assert!(!is_pac_url(&url, 3334));
        assert!(!is_pac_url("http://127.0.0.1:33333/commands/pac", 3333));
    }
}
