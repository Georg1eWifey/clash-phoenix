//! Plain Rust client for the Mihomo controller API.
//!
//! Adapted from `clash-verge-rev/tauri-plugin-mihomo` at revision
//! `43648f00f599762d7db96179d6737046cbf293b4` (GPL-3.0-only, original author
//! `oomeow`). All Tauri plugin glue, IPC wrappers, and TypeScript binding
//! derivations have been removed. See `LICENSE` in this crate for terms.

use std::time::Duration;

mod error;
mod mihomo;
pub mod models;
pub mod proxy_view;
mod rules;
mod stream;

pub use error::{Error, Result};
pub use mihomo::Mihomo;
pub use rules::RuleRef;

pub(crate) const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
pub(crate) const DOWNLOAD_FILE_TIMEOUT: Duration = Duration::from_secs(90);
// Must outlast mihomo's 20s provider fetch, or its error response is lost to a client timeout.
pub(crate) const PROVIDER_UPDATE_TIMEOUT: Duration = Duration::from_secs(30);
pub(crate) const LONG_OPERATION_TIMEOUT: Duration = Duration::from_secs(60);
