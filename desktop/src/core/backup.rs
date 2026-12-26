mod archive;

use crate::constants::files::DNS_CONFIG;
use crate::{config::Config, core::auto_backup, process::AsyncHandler, utils::dirs};
use anyhow::Error;
use archive::BackupWriter;
use parking_lot::Mutex;
use phoenix_logging::{Type, logging};
use phoenix_task::retry::{RetryError, RetryPolicy, retry};
use reqwest_dav::list_cmd::{ListEntity, ListFile, ListMultiStatus};
use std::{
    collections::HashMap,
    env::{consts::OS, temp_dir},
    error::Error as StdError,
    fmt,
    io::Write as _,
    num::NonZeroUsize,
    path::PathBuf,
    sync::LazyLock,
    time::Duration,
};
use tokio::{fs, time::timeout};
use tristr::alias::String;

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

const TIMEOUT_UPLOAD: u64 = 300;
const TIMEOUT_DOWNLOAD: u64 = 300;
const TIMEOUT_LIST: u64 = 30;
const TIMEOUT_DELETE: u64 = 30;

/// Settings that belong to this device's WebDAV server. Backups omit them, and neither a
/// restored backup nor an import may replace them.
pub(crate) const WEBDAV_KEYS: [&str; 4] = [
    "webdav_url",
    "webdav_username",
    "webdav_password",
    "webdav_accept_invalid_certs",
];

/// The WebDAV server's certificate could not be verified.
#[derive(Debug)]
pub(crate) struct UntrustedCertificate;

impl fmt::Display for UntrustedCertificate {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("the WebDAV server's certificate could not be verified")
    }
}

impl StdError for UntrustedCertificate {}

struct WebDavConfig {
    url: String,
    username: String,
    password: String,
    accept_invalid_certs: bool,
}

#[derive(Debug, Clone, Copy, Hash, Eq, PartialEq)]
enum Operation {
    Upload,
    Download,
    List,
    Delete,
}

impl Operation {
    const fn timeout(&self) -> u64 {
        match self {
            Self::Upload => TIMEOUT_UPLOAD,
            Self::Download => TIMEOUT_DOWNLOAD,
            Self::List => TIMEOUT_LIST,
            Self::Delete => TIMEOUT_DELETE,
        }
    }
}

/// Clients built from the current settings.
#[derive(Default)]
struct ClientCache {
    /// Advances with every reset, so that a request started before one cannot store its client.
    generation: u64,
    clients: HashMap<Operation, reqwest_dav::Client>,
}

#[derive(Default)]
pub struct WebDavClient {
    cache: Mutex<ClientCache>,
}

impl WebDavClient {
    pub fn global() -> &'static Self {
        static WEBDAV_CLIENT: LazyLock<WebDavClient> = LazyLock::new(WebDavClient::default);
        &WEBDAV_CLIENT
    }

    fn cached(&self, op: Operation) -> (u64, Option<reqwest_dav::Client>) {
        let cache = self.cache.lock();
        (cache.generation, cache.clients.get(&op).cloned())
    }

    fn remember(&self, generation: u64, op: Operation, client: reqwest_dav::Client) {
        let mut cache = self.cache.lock();
        if cache.generation == generation {
            cache.clients.insert(op, client);
        }
    }

    /// Names a rejected certificate, whichever request ran into it.
    fn failure(&self, error: reqwest_dav::Error) -> Error {
        if !matches!(&error, reqwest_dav::Error::Reqwest(error) if is_certificate_rejection(error)) {
            return error.into();
        }
        logging!(warn, Type::Backup, "Rejected the WebDAV server certificate: {error}");
        self.reset();
        UntrustedCertificate.into()
    }

    async fn get_client(&self, op: Operation) -> Result<reqwest_dav::Client, Error> {
        // Read before the settings: a later change must not find this client cached.
        let (generation, cached) = self.cached(op);
        if let Some(client) = cached {
            return Ok(client);
        }

        let config = {
            let verge = Config::verge().await.data_arc();
            if verge.webdav_url.is_none() || verge.webdav_username.is_none() || verge.webdav_password.is_none() {
                let msg: String =
                    "Unable to create web dav client, please make sure the webdav config is correct".into();
                return Err(anyhow::Error::msg(msg));
            }

            WebDavConfig {
                url: verge
                    .webdav_url
                    .clone()
                    .unwrap_or_default()
                    .trim_end_matches('/')
                    .into(),
                username: verge.webdav_username.clone().unwrap_or_default(),
                password: verge.webdav_password.clone().unwrap_or_default(),
                accept_invalid_certs: verge.webdav_accept_invalid_certs.unwrap_or_default(),
            }
        };

        let client = reqwest_dav::ClientBuilder::new()
            .set_agent(http_client(op, config.accept_invalid_certs)?)
            .set_host(config.url.into())
            .set_auth(reqwest_dav::Auth::Basic(config.username.into(), config.password.into()))
            .build()?;

        // 直接使用 MKCOL；部分服务器的 depth-0 PROPFIND 会误报解码错误。
        if let Err(e) = client.mkcol(dirs::BACKUP_DIR).await {
            let (status_code, message) = match &e {
                reqwest_dav::Error::Decode(reqwest_dav::DecodeError::Server(server_err)) => {
                    (Some(server_err.response_code), Some(server_err.message.as_str()))
                }
                reqwest_dav::Error::Decode(reqwest_dav::DecodeError::StatusMismatched(status_err)) => {
                    (Some(status_err.response_code), None)
                }
                reqwest_dav::Error::Reqwest(http_err) => (http_err.status().map(|s| s.as_u16()), None),
                _ => (None, None),
            };

            // 409 表示父目录不存在，不能按消息启发式处理。
            if status_code == Some(409) {
                logging!(
                    warn,
                    Type::Backup,
                    "Backup directory cannot be created because its parent folder does not exist"
                );
                self.reset();
                return Err(anyhow::Error::msg(
                    "Failed to create backup directory: parent directory does not exist",
                ));
            }

            // 405 是标准的已存在响应；部分服务器只在消息里说明。
            let already_exists = status_code == Some(405)
                || message.is_some_and(|m| {
                    let m = m.to_ascii_lowercase();
                    m.contains("already exist") || m.contains("already taken")
                });

            if already_exists {
                logging!(info, Type::Backup, "Backup directory already exists");
            } else {
                logging!(warn, Type::Backup, "Failed to create backup directory: {}", e);
                self.reset();
                let failure = self.failure(e);
                if failure.is::<UntrustedCertificate>() {
                    return Err(failure);
                }
                return Err(anyhow::Error::msg(format!(
                    "Failed to create backup directory: {failure}"
                )));
            }
        } else {
            logging!(info, Type::Backup, "Successfully created backup directory");
        }

        self.remember(generation, op, client.clone());
        Ok(client)
    }

    pub fn reset(&self) {
        let mut cache = self.cache.lock();
        cache.generation += 1;
        cache.clients.clear();
    }

    pub async fn upload(&self, file_path: PathBuf, file_name: String) -> Result<(), Error> {
        let client = self.get_client(Operation::Upload).await?;
        let webdav_path: String = format!("{}/{}", dirs::BACKUP_DIR, file_name).into();

        let file_content = fs::read(&file_path).await?;

        let delay = Duration::from_millis(500);
        let policy = RetryPolicy::fixed(NonZeroUsize::MIN.saturating_add(1), delay);
        retry(policy, |attempt| {
            let upload = timeout(
                Duration::from_secs(TIMEOUT_UPLOAD),
                client.put(&webdav_path, file_content.clone()),
            );
            async move {
                let error = match upload.await {
                    Ok(Ok(())) => return Ok(()),
                    Ok(Err(error)) => self.failure(error),
                    Err(elapsed) => elapsed.into(),
                };
                if error.is::<UntrustedCertificate>() {
                    return Err(RetryError::Stop(error));
                }
                if attempt + 1 < policy.attempts.get() {
                    logging!(warn, Type::Backup, "Upload failed: {error}, retrying in {delay:?}");
                }
                Err(RetryError::Retry(error))
            }
        })
        .await
    }

    pub async fn download(&self, filename: String, storage_path: PathBuf) -> Result<(), Error> {
        let client = self.get_client(Operation::Download).await?;
        let path = format!("{}/{}", dirs::BACKUP_DIR, filename);

        let fut = async {
            let response = client.get(path.as_str()).await.map_err(|error| self.failure(error))?;
            let content = response.bytes().await?;
            fs::write(&storage_path, &content).await?;
            Ok::<(), Error>(())
        };

        timeout(Duration::from_secs(TIMEOUT_DOWNLOAD), fut).await??;
        Ok(())
    }

    pub async fn list(&self) -> Result<Vec<ListFile>, Error> {
        let client = self.get_client(Operation::List).await?;
        let path = format!("{}/", dirs::BACKUP_DIR);

        let fut = async {
            let response = client.list_raw(path.as_str(), reqwest_dav::Depth::Number(1)).await?;
            let status = response.status();
            if !status.is_success() {
                return Err(reqwest_dav::Error::Decode(reqwest_dav::DecodeError::StatusMismatched(
                    reqwest_dav::StatusMismatchedError {
                        response_code: status.as_u16(),
                        expected_code: 207,
                    },
                )));
            }

            let xml = response.text().await?;
            let files = parse_webdav_list(&xml)?;
            let mut final_files = Vec::new();
            for file in files {
                if let ListEntity::File(file) = file {
                    final_files.push(file);
                }
            }
            Ok::<Vec<ListFile>, reqwest_dav::Error>(final_files)
        };

        timeout(Duration::from_secs(TIMEOUT_LIST), fut)
            .await?
            .map_err(|error| self.failure(error))
    }

    pub async fn delete(&self, file_name: String) -> Result<(), Error> {
        let client = self.get_client(Operation::Delete).await?;
        let path = format!("{}/{}", dirs::BACKUP_DIR, file_name);

        let fut = client.delete(&path);
        timeout(Duration::from_secs(TIMEOUT_DELETE), fut)
            .await?
            .map_err(|error| self.failure(error))
    }
}

fn http_client(operation: Operation, accept_invalid_certs: bool) -> reqwest::Result<reqwest::Client> {
    reqwest::Client::builder()
        .use_rustls_tls()
        .danger_accept_invalid_certs(accept_invalid_certs)
        .timeout(Duration::from_secs(operation.timeout()))
        .user_agent(format!("clash-phoenix/{APP_VERSION} ({OS} WebDAV-Client)"))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 5 {
                attempt.error("重定向次数过多")
            } else {
                attempt.follow()
            }
        }))
        .build()
}

fn is_certificate_rejection(error: &reqwest::Error) -> bool {
    let mut next = error.source();
    while let Some(mut cause) = next {
        // `io::Error::source` skips the error it wraps, and TLS failures are wrapped twice.
        while let Some(inner) = cause.downcast_ref::<std::io::Error>().and_then(std::io::Error::get_ref) {
            cause = inner;
        }
        if let Some(rustls::Error::InvalidCertificate(_)) = cause.downcast_ref() {
            return true;
        }
        next = cause.source();
    }
    false
}

fn parse_webdav_list(xml: &str) -> Result<Vec<ListEntity>, reqwest_dav::Error> {
    // Some WebDAV servers emit RFC 2822's numeric UTC offset instead of HTTP-date's `GMT`.
    let normalized_xml = xml.replace(" +0000</", " GMT</");
    let multi_status: ListMultiStatus = reqwest_dav::re_exports::serde_xml_rs::from_str(&normalized_xml)?;
    multi_status.responses.into_iter().map(ListEntity::try_from).collect()
}

const NAME_MARKER: &str = "-backup-";
const NAME_SYSTEMS: [&str; 3] = ["windows", "linux", "macos"];
const NAME_TIME_SHAPE: &[u8] = b"0000-00-00_00-00-00";

/// The name of a backup made on this system at `time`.
pub(crate) fn backup_file_name(time: chrono::DateTime<chrono::Local>) -> String {
    format!("{OS}{NAME_MARKER}{}.zip", time.format("%Y-%m-%d_%H-%M-%S")).into()
}

/// Whether `name` is exactly a name this app gives a backup. Only such files are listed, restored
/// or deleted, because the backup folder may hold files of the user's own.
pub(crate) fn is_backup_file_name(name: &str) -> bool {
    let Some((system, rest)) = name.strip_suffix(".zip").and_then(|stem| stem.split_once(NAME_MARKER)) else {
        return false;
    };
    let Some((time, suffix)) = rest.split_at_checked(NAME_TIME_SHAPE.len()) else {
        return false;
    };
    NAME_SYSTEMS.contains(&system)
        && time.bytes().zip(NAME_TIME_SHAPE).all(|(byte, &shape)| {
            if shape == b'0' {
                byte.is_ascii_digit()
            } else {
                byte == shape
            }
        })
        && (suffix.is_empty() || auto_backup::is_auto_suffix(suffix))
}

pub async fn create_backup() -> Result<(String, PathBuf), Error> {
    let zip_file_name = backup_file_name(chrono::Local::now());
    let zip_path = temp_dir().join(zip_file_name.as_str());

    let value = zip_path.clone();
    let file = AsyncHandler::spawn_blocking(move || std::fs::File::create(&value)).await??;
    let mut archive = BackupWriter::new(file)?;

    if let Ok(mut entries) = fs::read_dir(dirs::app_profiles_dir()?).await {
        while let Some(entry) = entries.next_entry().await? {
            let path = entry.path();
            if path.is_file() {
                let file_name_os = entry.file_name();
                let file_name = file_name_os
                    .to_str()
                    .ok_or_else(|| anyhow::Error::msg("Invalid file name encoding"))?;
                let mut entry = archive.start_profile(file_name)?;
                let file_content = fs::read(&path).await?;
                entry.write_all(&file_content)?;
            }
        }
    }

    archive
        .start_file(dirs::CLASH_CONFIG)?
        .write_all(&fs::read(dirs::clash_path()?).await?)?;

    let verge_text = fs::read_to_string(dirs::verge_path()?).await?;
    let mut verge_config: serde_json::Value = serde_yaml_ng::from_str(&verge_text)?;
    if let Some(obj) = verge_config.as_object_mut() {
        for key in WEBDAV_KEYS.into_iter().chain(["backup_dir"]) {
            obj.remove(key);
        }
    }
    archive
        .start_file(dirs::VERGE_CONFIG)?
        .write_all(serde_yaml_ng::to_string(&verge_config)?.as_bytes())?;

    let dns_config_path = dirs::app_home_dir()?.join(DNS_CONFIG);
    if dns_config_path.exists() {
        archive
            .start_file(DNS_CONFIG)?
            .write_all(&fs::read(&dns_config_path).await?)?;
    }

    archive
        .start_file(dirs::PROFILE_YAML)?
        .write_all(&fs::read(dirs::profiles_path()?).await?)?;
    archive.finish()?;
    Ok((zip_file_name, zip_path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustls::pki_types::PrivatePkcs8KeyDer;
    use std::sync::Arc;
    use tokio::{
        io::{AsyncReadExt as _, AsyncWriteExt as _},
        net::TcpListener,
    };
    use tokio_rustls::TlsAcceptor;

    /// Serves HTTPS with a certificate that no trust store knows.
    async fn self_signed_server() -> Result<std::string::String, Error> {
        let issued = rcgen::generate_simple_self_signed(["127.0.0.1".to_owned()])?;
        let key = PrivatePkcs8KeyDer::from(issued.signing_key.serialize_der());
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()?
            .with_no_client_auth()
            .with_single_cert(vec![issued.cert.der().clone()], key.into())?;
        let acceptor = TlsAcceptor::from(Arc::new(config));
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let url = format!("https://{}/", listener.local_addr()?);
        AsyncHandler::spawn(move || async move {
            while let Ok((stream, _)) = listener.accept().await {
                if let Ok(mut stream) = acceptor.accept(stream).await {
                    // Closing with an unread request would reset the connection.
                    let _ = stream.read(&mut [0; 1024]).await;
                    let _ = stream
                        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await;
                    let _ = stream.shutdown().await;
                }
            }
        });
        Ok(url)
    }

    #[tokio::test]
    async fn unverified_certificates_need_the_users_permission() -> Result<(), Error> {
        let url = self_signed_server().await?;
        let rejected = http_client(Operation::List, false)?.get(&url).send().await;
        assert!(rejected.is_err_and(|error| is_certificate_rejection(&error)));

        let accepted = http_client(Operation::List, true)?.get(&url).send().await?;
        assert!(accepted.status().is_success());
        Ok(())
    }

    #[test]
    fn a_request_older_than_a_settings_change_leaves_no_client_behind() -> Result<(), Error> {
        let webdav = WebDavClient::default();
        let trusting = reqwest_dav::ClientBuilder::new()
            .set_host("https://127.0.0.1".to_owned())
            .build()?;

        let (started, _) = webdav.cached(Operation::List);
        webdav.reset();
        webdav.remember(started, Operation::List, trusting.clone());
        let (current, cached) = webdav.cached(Operation::List);
        assert!(cached.is_none());

        webdav.remember(current, Operation::List, trusting);
        assert!(webdav.cached(Operation::List).1.is_some());
        Ok(())
    }

    #[test]
    fn only_names_this_app_generates_count_as_backups() {
        assert!(is_backup_file_name(&backup_file_name(chrono::Local::now())));
        for name in [
            "windows-backup-2026-12-24_16-30-12.zip",
            "linux-backup-2026-01-02_03-04-05-auto-scheduled.zip",
            "macos-backup-2026-01-02_03-04-05-auto-merge.zip",
            "windows-backup-2026-01-02_03-04-05-auto-script.zip",
        ] {
            assert!(is_backup_file_name(name), "{name}");
        }
        for name in [
            "my-auto-photos.zip",
            "windows-backup-2026-12-24_16-30-12.zip.bak",
            "windows-backup-2026-12-24_16-30-12.ZIP",
            "windows-backup-2026-12-24_16-30-12 (1).zip",
            "windows-backup-2026-12-24_16-30-12-auto-.zip",
            "windows-backup-2026-12-24_16-30-12-auto-photos.zip",
            "windows-backup-2026-12-24_16-30-12-auto-merge-old.zip",
            "windows-backup-2026-12-24_16-30.zip",
            "windows-backup-2026-12-24 16-30-12.zip",
            "android-backup-2026-12-24_16-30-12.zip",
            "old-windows-backup-2026-12-24_16-30-12.zip",
            "windows-backup-2026-12-24_16-30-1é.zip",
            "../windows-backup-2026-12-24_16-30-12.zip",
            r"..\windows-backup-2026-12-24_16-30-12.zip",
            "windows-backup-2026-12-24_16-30-12-auto-merge/../x.zip",
            "",
        ] {
            assert!(!is_backup_file_name(name), "{name}");
        }
    }

    #[tokio::test]
    async fn an_unreachable_server_is_not_a_certificate_problem() -> Result<(), Error> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let url = format!("https://{}/", listener.local_addr()?);
        drop(listener);
        let failed = http_client(Operation::List, false)?.get(&url).send().await;
        assert!(failed.is_err_and(|error| !is_certificate_rejection(&error)));
        Ok(())
    }
}
