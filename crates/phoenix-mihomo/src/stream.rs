// Adapted from clash-verge-rev/tauri-plugin-mihomo @ 43648f00f599762d7db96179d6737046cbf293b4 (GPL-3.0-only).

use futures::stream::{SplitSink, SplitStream};
#[cfg(unix)]
use tokio::net::UnixStream;
#[cfg(windows)]
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient};
use tokio_tungstenite::{WebSocketStream, tungstenite::Message};
#[cfg(windows)]
use windows_sys::Win32::Foundation::ERROR_PIPE_BUSY;

use crate::{Error, Result};

#[cfg(unix)]
pub(crate) type SocketStream = UnixStream;
#[cfg(windows)]
pub(crate) type SocketStream = NamedPipeClient;

pub(crate) type WsStream = WebSocketStream<SocketStream>;
pub(crate) type WsReadKind = SplitStream<WsStream>;
pub(crate) type WsWriteKind = SplitSink<WsStream, Message>;

#[cfg(windows)]
#[derive(Default)]
pub(crate) struct PipeRetry(u8);

#[cfg(windows)]
impl PipeRetry {
    pub(crate) async fn wait(&mut self, error: &(dyn std::error::Error + Send + Sync + 'static)) -> bool {
        fn busy(mut cause: &(dyn std::error::Error + 'static)) -> bool {
            loop {
                if let Some(io) = cause.downcast_ref::<std::io::Error>() {
                    return io.raw_os_error() == Some(ERROR_PIPE_BUSY as i32);
                }
                let Some(next) = cause.source() else { return false };
                cause = next;
            }
        }
        if self.0 >= 8 || !busy(error) {
            return false;
        }
        let delay = (1_u64 << self.0).min(50);
        self.0 += 1;
        tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
        true
    }
}

pub(crate) async fn connect_to_socket(socket_path: &str) -> Result<SocketStream> {
    #[cfg(unix)]
    {
        if !std::path::Path::new(socket_path).exists() {
            return Err(Error::Io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("socket path: {socket_path} not found"),
            )));
        }
        Ok(UnixStream::connect(socket_path).await?)
    }

    #[cfg(windows)]
    {
        let mut retry = PipeRetry::default();
        loop {
            match ClientOptions::new().open(socket_path) {
                Ok(client) => return Ok(client),
                Err(e) if retry.wait(&e).await => {}
                Err(e) => {
                    log::debug!("failed to connect to named pipe: {socket_path}, {e}");
                    return Err(Error::FailedResponse(format!(
                        "Failed to connect to named pipe: {socket_path}, {e}"
                    )));
                }
            }
        }
    }
}
