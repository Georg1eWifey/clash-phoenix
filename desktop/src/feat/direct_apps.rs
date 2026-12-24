//! Running programs offered for the list of apps that never use the proxy.

use crate::config::Config;
use crate::core::handle::Handle;
use crate::process::AsyncHandler;
use anyhow::Result;
use phoenix_logging::{Type, logging};
use phoenix_mihomo::models::ConnectionMetaData;
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::Mutex;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunningApp {
    pub name: String,
    pub path: Option<String>,
}

/// How many lookups live, and the turn to change the mode of the core.
static LOOKUPS: AtomicUsize = AtomicUsize::new(0);
static MODE: Mutex<()> = Mutex::const_new(());

/// The core names the program behind a connection only when a rule needs it. While this
/// lives it does so for every new one; dropping the last returns to the loaded configuration.
pub struct ProcessLookup(());

impl Default for ProcessLookup {
    fn default() -> Self {
        LOOKUPS.fetch_add(1, Ordering::SeqCst);
        Self(())
    }
}

impl Drop for ProcessLookup {
    fn drop(&mut self) {
        LOOKUPS.fetch_sub(1, Ordering::SeqCst);
        AsyncHandler::spawn(|| async {
            let _turn = MODE.lock().await;
            // A newer list may have opened meanwhile.
            if LOOKUPS.load(Ordering::SeqCst) > 0 {
                return;
            }
            let runtime = Config::runtime().await.latest_arc();
            let mode = runtime
                .config
                .as_ref()
                .and_then(|config| config.get("find-process-mode")?.as_str())
                .unwrap_or("strict");
            set_process_mode(mode).await;
        });
    }
}

async fn set_process_mode(mode: &str) {
    if let Err(err) = Handle::mihomo()
        .patch_base_config(&json!({ "find-process-mode": mode }))
        .await
    {
        logging!(warn, Type::Core, "Failed to set find-process-mode to {mode}: {err}");
    }
}

/// Programs with an open connection. The lookup is taken along so a late reply cannot
/// leave it switched on.
pub async fn list_running_apps(_lookup: Arc<ProcessLookup>) -> Result<Vec<RunningApp>> {
    {
        let _turn = MODE.lock().await;
        set_process_mode("always").await;
    }
    let connections = Handle::mihomo().get_connections().await?.connections;
    Ok(distinct_apps(
        connections.iter().flatten().map(|connection| &connection.metadata),
    ))
}

/// The last component of a program's path.
pub fn program_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn distinct_apps<'a>(connections: impl Iterator<Item = &'a ConnectionMetaData>) -> Vec<RunningApp> {
    let mut apps = BTreeMap::new();
    for metadata in connections {
        let path = Some(&metadata.process_path).filter(|path| !path.is_empty());
        let name = match path {
            Some(path) if metadata.process.is_empty() => program_name(path),
            _ => &metadata.process,
        };
        if name.is_empty() {
            continue;
        }
        let key = (name.to_lowercase(), path.map(|path| path.to_lowercase()));
        apps.entry(key).or_insert_with(|| RunningApp {
            name: name.to_owned(),
            path: path.cloned(),
        });
    }
    apps.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::{ConnectionMetaData, distinct_apps};

    #[test]
    fn each_program_file_is_listed_once() {
        let connection = |process: &str, path: &str| ConnectionMetaData {
            process: process.into(),
            process_path: path.into(),
            ..Default::default()
        };
        let connections = [
            connection("b.exe", r"C:\B\b.exe"),
            connection("", r"D:\A\a.exe"),
            connection("B.exe", r"c:\b\B.exe"),
            connection("b.exe", r"D:\other\b.exe"),
            connection("", ""),
        ];

        let apps: Vec<_> = distinct_apps(connections.iter())
            .into_iter()
            .map(|app| (app.name, app.path.unwrap_or_default()))
            .collect();

        assert_eq!(
            apps,
            [
                ("a.exe".to_owned(), r"D:\A\a.exe".to_owned()),
                ("b.exe".to_owned(), r"C:\B\b.exe".to_owned()),
                ("b.exe".to_owned(), r"D:\other\b.exe".to_owned()),
            ]
        );
    }
}
