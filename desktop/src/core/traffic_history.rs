//! Local, opt-in connection accounting independent of any window.
mod ledger;

use crate::{
    config::{Config, IVerge, runtime::IRuntime},
    core::{CoreManager, manager::RunningMode},
    utils::{
        connections_stream::{self, ConnectionStream},
        dirs, help,
    },
};
use anyhow::{Result, ensure};
use chrono::{DateTime, Local, Utc};
pub(crate) use ledger::{Bytes, Group, Period, Route};
use ledger::{History, Session};
use phoenix_logging::{Type, logging};

use phoenix_task::draft::SharedDraft;
use serde::{Deserialize, Serialize};
use serde_yaml_ng::Value;
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::sync::{Mutex, OnceCell, watch};

const VERSION: u8 = 1;

#[derive(Serialize, Deserialize)]
struct Saved {
    version: u8,
    history: History,
}

struct Storage {
    file: Saved,
    dirty: bool,
}

impl Storage {
    async fn load(path: &Path) -> Self {
        let result: Result<Saved> = async {
            let bytes = tokio::fs::read(path).await?;
            let saved: Saved = serde_json::from_slice(&bytes)?;
            ensure!(saved.version == VERSION, "Unsupported traffic history version");
            Ok(saved)
        }
        .await;
        let mut file = result.unwrap_or_else(|err| {
            logging!(warn, Type::Core, "Starting with empty traffic history: {err}");
            Saved {
                version: VERSION,
                history: History::default(),
            }
        });
        let dirty = file.history.prune(Local::now().date_naive());
        Self { file, dirty }
    }

    async fn save(&mut self, path: &Path) -> Result<()> {
        self.dirty |= self.file.history.prune(Local::now().date_naive());
        if self.dirty {
            let json = serde_json::to_string(&self.file)?;
            help::save_yaml_str(path, &json, None).await?;
            self.dirty = false;
        }
        Ok(())
    }

    async fn clear(&mut self, path: &Path) -> Result<()> {
        match tokio::fs::remove_file(path).await {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(err.into()),
        }
        self.file.history = History::default();
        self.dirty = false;
        Ok(())
    }
}

fn direct_nodes(runtime: &IRuntime) -> HashSet<String> {
    runtime
        .config
        .as_ref()
        .and_then(|config| config.get("proxies"))
        .and_then(Value::as_sequence)
        .into_iter()
        .flatten()
        .filter(|node| node.get("type").and_then(Value::as_str) == Some("direct"))
        .filter_map(|node| node.get("name")?.as_str().map(str::to_owned))
        .collect()
}

struct Recorder {
    enabled: AtomicBool,
    session: watch::Sender<Option<DateTime<Utc>>>,
    path: PathBuf,
    // Serialize saves with deletion so a pending write cannot resurrect cleared history.
    storage: OnceCell<Mutex<Storage>>,
}

impl Recorder {
    async fn storage(&self) -> &Mutex<Storage> {
        self.storage
            .get_or_init(|| async { Mutex::new(Storage::load(&self.path).await) })
            .await
    }

    async fn flush(&self) -> bool {
        if let Err(err) = self.storage().await.lock().await.save(&self.path).await {
            logging!(warn, Type::Core, "Could not save traffic history: {err:#}");
            return false;
        }
        true
    }

    async fn record<G>(&self, began: DateTime<Utc>, stream: ConnectionStream, running_config: impl Fn() -> G + Send)
    where
        G: Future<Output = SharedDraft<IRuntime>> + Send,
    {
        let mut session = Session::new(began);
        let mut config = SharedDraft::<IRuntime>::default();
        let storage = self.storage().await;
        while let Some(frame) = stream.recv().await {
            let running = running_config().await;
            if !Arc::ptr_eq(&config, &running) {
                session.direct_nodes = direct_nodes(&running);
                config = running;
            }
            let mut store = storage.lock().await;
            if *self.session.borrow() != Some(began) {
                return;
            }
            store.dirty |= session.record(&mut store.file.history, &frame, Local::now().date_naive());
        }
    }
}

static RECORDER: OnceLock<Recorder> = OnceLock::new();

pub(crate) async fn init() {
    let path = match dirs::app_home_dir() {
        Ok(home) => home.join("traffic-history.json"),
        Err(err) => {
            logging!(warn, Type::Core, "Traffic history unavailable: {err}");
            return;
        }
    };
    let recorder = RECORDER.get_or_init(|| {
        let (session, _) = watch::channel(None);
        Recorder {
            enabled: AtomicBool::new(false),
            session,
            path,
            storage: OnceCell::new(),
        }
    });
    tokio::spawn(phoenix_task::watch_task::run(
        recorder.session.subscribe(),
        move |began, mut changes| async move {
            tokio::select! {
                biased;
                _ = changes.changed() => {}
                () = recorder.record(
                    began,
                    connections_stream::connections(),
                    || async { Config::runtime().await.data_arc() },
                ) => {}
            }
        },
        |_| logging!(error, Type::Core, "Traffic recorder panicked"),
    ));
    publish_settings(&Config::verge().await.data_arc());
    tokio::spawn(async move {
        // Pending changes and retention still apply after recording stops.
        loop {
            tokio::time::sleep(Duration::from_secs(60)).await;
            recorder.flush().await;
        }
    });
}

pub(crate) fn publish_settings(verge: &IVerge) {
    if let Some(recorder) = RECORDER.get() {
        recorder
            .enabled
            .store(verge.enable_traffic_history.unwrap_or(false), Ordering::Release);
        reconcile();
    }
}

pub(crate) fn reconcile() {
    if let Some(recorder) = RECORDER.get() {
        recorder.session.send_if_modified(|session| {
            let running = recorder.enabled.load(Ordering::Acquire)
                && !matches!(*CoreManager::global().get_running_mode(), RunningMode::NotRunning);
            if running == session.is_some() {
                return false;
            }
            *session = running.then(Utc::now);
            true
        });
    }
}

pub(crate) async fn flush_on_exit() -> bool {
    let Some(recorder) = RECORDER.get() else { return true };
    match tokio::time::timeout(Duration::from_millis(750), recorder.flush()).await {
        Ok(saved) => saved,
        Err(_) => {
            logging!(warn, Type::Core, "Timed out saving traffic history on exit");
            false
        }
    }
}

pub(crate) async fn clear() -> Result<()> {
    let recorder = RECORDER
        .get()
        .ok_or_else(|| anyhow::anyhow!("Traffic history unavailable"))?;
    let mut store = recorder.storage().await.lock().await;
    store.clear(&recorder.path).await?;
    // Discard queued frames and baseline still-open connections at the clear boundary.
    recorder.session.send_if_modified(|session| {
        if session.is_none() {
            return false;
        }
        *session = Some(Utc::now());
        true
    });
    drop(store);
    Ok(())
}

pub(crate) async fn totals(period: Period, group: Group, route: Route) -> Vec<(Option<String>, Bytes)> {
    let Some(recorder) = RECORDER.get() else {
        return Vec::new();
    };
    recorder
        .storage()
        .await
        .lock()
        .await
        .file
        .history
        .totals(Local::now().date_naive(), period, group, route)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::connections_stream::ConnectionFrame;
    use phoenix_mihomo::models::{Connection, Connections};

    fn frame(download: u64) -> Connections {
        Connections {
            connections: Some(vec![Connection {
                id: "a".into(),
                start: DateTime::UNIX_EPOCH.to_rfc3339(),
                download,
                ..Default::default()
            }]),
            ..Default::default()
        }
    }

    #[tokio::test(start_paused = true)]
    async fn reconnect_keeps_the_live_baseline() {
        let began = DateTime::UNIX_EPOCH;
        let recorder = Recorder {
            enabled: AtomicBool::new(true),
            session: watch::channel(Some(began)).0,
            path: std::env::temp_dir().join(format!("traffic-history-{}.json", nanoid::nanoid!())),
            storage: OnceCell::new(),
        };
        let storage = recorder.storage().await;
        let hub = parking_lot::Mutex::new(std::sync::Weak::new());
        let mut counters = [12, 22].into_iter();
        let stream = connections_stream::subscribe(&hub, move || {
            let (send, receive) = tokio::sync::mpsc::channel(1);
            if let Some(n) = counters.next() {
                let _ = send.try_send(frame(n));
            }
            std::future::ready(Ok(receive))
        });
        let record = recorder.record(began, stream, || std::future::ready(SharedDraft::<IRuntime>::default()));
        // Each socket closes after one frame, with 300 ms between subscriptions.
        assert!(tokio::time::timeout(Duration::from_millis(500), record).await.is_err());
        let rows =
            storage
                .lock()
                .await
                .file
                .history
                .totals(Local::now().date_naive(), Period::Today, Group::Apps, Route::All);
        assert_eq!(rows[0].1.down, 22);
    }

    #[test]
    fn only_direct_nodes_are_picked_from_the_config() {
        let config = "proxies: [{name: Plain, type: direct}, {name: Node, type: trojan}, {type: direct}]";
        let runtime = IRuntime {
            config: serde_yaml_ng::from_str(config).unwrap(),
            ..Default::default()
        };
        assert_eq!(direct_nodes(&runtime), HashSet::from(["Plain".to_owned()]));
        assert!(direct_nodes(&IRuntime::default()).is_empty());
    }

    #[tokio::test]
    async fn corrupt_history_recovers_and_clear_removes_persisted_and_pending_usage() -> Result<()> {
        let path = std::env::temp_dir().join(format!("traffic-history-{}.json", nanoid::nanoid!()));
        tokio::fs::write(&path, b"{broken").await?;
        let today = Local::now().date_naive();
        let mut store = Storage::load(&path).await;
        let read = |store: &Storage| store.file.history.totals(today, Period::Today, Group::Apps, Route::All);
        assert!(read(&store).is_empty());
        let mut session = Session::new(DateTime::UNIX_EPOCH);
        store.dirty = session.record(&mut store.file.history, &ConnectionFrame::from(frame(12)), today);
        store.save(&path).await?;
        assert_eq!(read(&Storage::load(&path).await)[0].1.down, 12);
        store.dirty = session.record(&mut store.file.history, &ConnectionFrame::from(frame(23)), today);
        store.clear(&path).await?;
        store.save(&path).await?;
        assert!(read(&store).is_empty());
        assert!(!path.exists());
        let mut restarted = Session::new(Utc::now());
        assert!(!restarted.record(&mut store.file.history, &ConnectionFrame::from(frame(50)), today));
        assert!(restarted.record(&mut store.file.history, &ConnectionFrame::from(frame(52)), today));
        assert_eq!(read(&store)[0].1.down, 2);
        Ok(())
    }
}
