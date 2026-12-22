// Adapted from clash-verge-rev/tauri-plugin-mihomo @ 43648f00f599762d7db96179d6737046cbf293b4 (GPL-3.0-only).

use serde::{Serialize, ser::Serializer};

use crate::models::WsConnectionId;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Missing {0} parameter")]
    MissingPathParameter(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Reqwest(#[from] reqwest::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("Websocket error: {0}")]
    Websocket(String),
    #[error("Connection not found for the given id: {0}")]
    ConnectionNotFound(WsConnectionId),
    #[error(transparent)]
    InvalidHeaderValue(#[from] http::header::InvalidHeaderValue),
    #[error(transparent)]
    InvalidHeaderName(#[from] http::header::InvalidHeaderName),
    #[error("IPC send timeout")]
    Timeout(#[from] tokio::time::error::Elapsed),
    #[error("The {0} method not supported")]
    MethodNotSupported(String),
    #[error("Failed Response, {0}")]
    FailedResponse(String),
    #[error(transparent)]
    HttpError(#[from] http::Error),
    #[error("Parse error, {0}")]
    ParseError(String),
}

impl Serialize for Error {
    #[inline]
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.to_string().as_ref())
    }
}

impl From<tokio_tungstenite::tungstenite::Error> for Error {
    #[inline]
    fn from(e: tokio_tungstenite::tungstenite::Error) -> Self {
        Self::Websocket(e.to_string())
    }
}

impl From<std::string::FromUtf8Error> for Error {
    #[inline]
    fn from(e: std::string::FromUtf8Error) -> Self {
        Self::ParseError(e.to_string())
    }
}

impl From<std::num::ParseIntError> for Error {
    #[inline]
    fn from(e: std::num::ParseIntError) -> Self {
        Self::ParseError(e.to_string())
    }
}
