// Adapted from clash-verge-rev/tauri-plugin-mihomo @ 43648f00f599762d7db96179d6737046cbf293b4 (GPL-3.0-only).

use std::{
    pin::Pin,
    task::{Context, Poll},
};

use futures::{
    SinkExt as _, Stream, StreamExt as _,
    stream::{SplitSink, SplitStream},
};
use pin_project::pin_project;
#[cfg(unix)]
use tokio::net::UnixStream;
#[cfg(windows)]
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::TcpStream,
};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, tungstenite::Message};
#[cfg(windows)]
use windows_sys::Win32::Foundation::ERROR_PIPE_BUSY;

use crate::{Error, Result};

pub(crate) enum WsStream {
    Tcp(WebSocketStream<MaybeTlsStream<TcpStream>>),
    Socket(WebSocketStream<SocketStreamKind>),
}

impl From<WebSocketStream<MaybeTlsStream<TcpStream>>> for WsStream {
    fn from(value: WebSocketStream<MaybeTlsStream<TcpStream>>) -> Self {
        Self::Tcp(value)
    }
}

impl From<WebSocketStream<SocketStreamKind>> for WsStream {
    fn from(value: WebSocketStream<SocketStreamKind>) -> Self {
        Self::Socket(value)
    }
}

impl WsStream {
    pub(crate) fn split(self) -> (WsWriteKind, WsReadKind) {
        match self {
            Self::Tcp(stream) => {
                let (write, read) = stream.split();
                (WsWriteKind::Tcp(write), WsReadKind::Tcp(read))
            }
            Self::Socket(stream) => {
                let (write, read) = stream.split();
                (WsWriteKind::Socket(write), WsReadKind::Socket(read))
            }
        }
    }
}

pub(crate) enum WsReadKind {
    Tcp(SplitStream<WebSocketStream<MaybeTlsStream<TcpStream>>>),
    Socket(SplitStream<WebSocketStream<SocketStreamKind>>),
}

impl Stream for WsReadKind {
    type Item = std::result::Result<Message, tokio_tungstenite::tungstenite::Error>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        match self.get_mut() {
            Self::Tcp(read) => read.poll_next_unpin(cx),
            Self::Socket(read) => read.poll_next_unpin(cx),
        }
    }
}

pub(crate) enum WsWriteKind {
    Tcp(SplitSink<WebSocketStream<MaybeTlsStream<TcpStream>>, Message>),
    Socket(SplitSink<WebSocketStream<SocketStreamKind>, Message>),
}

impl WsWriteKind {
    pub(crate) async fn send(&mut self, message: Message) -> Result<()> {
        match self {
            Self::Tcp(write) => write.send(message).await?,
            Self::Socket(write) => write.send(message).await?,
        }
        Ok(())
    }
}

#[pin_project(project = WrapStreamProj)]
pub(crate) enum SocketStreamKind {
    #[cfg(unix)]
    Unix(#[pin] UnixStream),
    #[cfg(windows)]
    NamedPipe(#[pin] NamedPipeClient),
}

impl AsyncRead for SocketStreamKind {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        match self.project() {
            #[cfg(unix)]
            WrapStreamProj::Unix(s) => s.poll_read(cx, buf),
            #[cfg(windows)]
            WrapStreamProj::NamedPipe(s) => s.poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for SocketStreamKind {
    fn poll_write(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<std::io::Result<usize>> {
        match self.project() {
            #[cfg(unix)]
            WrapStreamProj::Unix(s) => s.poll_write(cx, buf),
            #[cfg(windows)]
            WrapStreamProj::NamedPipe(s) => s.poll_write(cx, buf),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        match self.project() {
            #[cfg(unix)]
            WrapStreamProj::Unix(s) => s.poll_flush(cx),
            #[cfg(windows)]
            WrapStreamProj::NamedPipe(s) => s.poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        match self.project() {
            #[cfg(unix)]
            WrapStreamProj::Unix(s) => s.poll_shutdown(cx),
            #[cfg(windows)]
            WrapStreamProj::NamedPipe(s) => s.poll_shutdown(cx),
        }
    }
}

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

pub(crate) async fn connect_to_socket(socket_path: &str) -> Result<SocketStreamKind> {
    #[cfg(unix)]
    {
        if !std::path::Path::new(socket_path).exists() {
            return Err(Error::Io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("socket path: {socket_path} not found"),
            )));
        }
        Ok(SocketStreamKind::Unix(UnixStream::connect(socket_path).await?))
    }

    #[cfg(windows)]
    {
        let mut retry = PipeRetry::default();
        let client = loop {
            match ClientOptions::new().open(socket_path) {
                Ok(client) => break client,
                Err(e) if retry.wait(&e).await => {}
                Err(e) => {
                    log::debug!("failed to connect to named pipe: {socket_path}, {e}");
                    return Err(Error::FailedResponse(format!(
                        "Failed to connect to named pipe: {socket_path}, {e}"
                    )));
                }
            }
        };
        Ok(SocketStreamKind::NamedPipe(client))
    }
}
