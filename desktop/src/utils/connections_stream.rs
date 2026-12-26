use crate::{Type, core::handle, logging};
use parking_lot::Mutex;
use phoenix_mihomo::models::{Connection, Connections};
use std::{
    sync::{Arc, Weak},
    time::Duration,
};
use tokio::sync::mpsc;

#[cfg(target_os = "macos")]
pub use tray::{
    MihomoWsEventStream, StreamConsumeState, TrafficSpeedEvent, connect_traffic_stream, disconnect_connection,
};

#[cfg(target_os = "macos")]
mod tray {
    use crate::{Type, core::handle, logging};
    use anyhow::Result;
    use phoenix_mihomo::models::WsConnectionId;
    use serde::Deserialize;
    use std::time::Duration;
    use tokio::sync::mpsc;
    use tokio::time::Instant;

    /// Bounds memory use if the consumer falls behind the WebSocket.
    const MIHOMO_WS_STREAM_BUFFER_SIZE: usize = 8;
    const MIHOMO_WS_STREAM_CLOSE_CODE: u64 = 1000;

    #[derive(Debug, Clone, Copy)]
    pub struct TrafficSpeedEvent {
        pub up: u64,
        pub down: u64,
    }

    pub enum StreamConsumeState<T> {
        Event(T),
        Closed,
        Stale,
        ExitRequested,
    }

    enum InternalWsEvent<T> {
        Data(T),
    }

    pub struct MihomoWsEventStream<T> {
        pub connection_id: WsConnectionId,
        receiver: mpsc::Receiver<InternalWsEvent<T>>,
        last_valid_event_at: Instant,
    }

    #[derive(Deserialize)]
    struct TrafficPayload {
        up: u64,
        down: u64,
    }

    fn parse_traffic_event(data: &[u8]) -> Option<InternalWsEvent<TrafficSpeedEvent>> {
        let payload = serde_json::from_slice::<TrafficPayload>(data).ok()?;
        Some(InternalWsEvent::Data(TrafficSpeedEvent {
            up: payload.up,
            down: payload.down,
        }))
    }

    fn try_send_internal_event<T>(message_tx: &mpsc::Sender<InternalWsEvent<T>>, event: InternalWsEvent<T>) {
        if let Err(err) = message_tx.try_send(event) {
            match err {
                // A later real-time sample supersedes one dropped from a full queue.
                tokio::sync::mpsc::error::TrySendError::Full(_) => {}
                tokio::sync::mpsc::error::TrySendError::Closed(_) => {}
            }
        }
    }

    pub async fn connect_traffic_stream() -> Result<MihomoWsEventStream<TrafficSpeedEvent>> {
        let (message_tx, message_rx) =
            mpsc::channel::<InternalWsEvent<TrafficSpeedEvent>>(MIHOMO_WS_STREAM_BUFFER_SIZE);
        let connection_id = handle::Handle::mihomo()
            .ws_traffic({
                let message_tx = message_tx.clone();
                move |message| {
                    if let Some(event) = parse_traffic_event(message.as_bytes()) {
                        try_send_internal_event(&message_tx, event);
                    }
                }
            })
            .await?;
        drop(message_tx);
        Ok(MihomoWsEventStream {
            connection_id,
            receiver: message_rx,
            last_valid_event_at: Instant::now(),
        })
    }

    impl<T> MihomoWsEventStream<T> {
        pub async fn next_event<F>(&mut self, stale_timeout: Duration, should_exit: F) -> StreamConsumeState<T>
        where
            F: Fn() -> bool,
        {
            let sleep = tokio::time::sleep(stale_timeout);
            tokio::pin!(sleep);

            loop {
                if should_exit() {
                    return StreamConsumeState::ExitRequested;
                }

                tokio::select! {
                    maybe_event = self.receiver.recv() => {
                        match maybe_event {
                            Some(InternalWsEvent::Data(event)) => {
                                self.last_valid_event_at = Instant::now();
                                sleep.as_mut().reset(self.last_valid_event_at + stale_timeout);
                                return StreamConsumeState::Event(event);
                            }
                            None => return StreamConsumeState::Closed,
                        }
                    }
                    _ = &mut sleep => {
                        if self.last_valid_event_at.elapsed() >= stale_timeout {
                            return StreamConsumeState::Stale;
                        }
                        sleep.as_mut().reset(self.last_valid_event_at + stale_timeout);
                    }
                }
            }
        }
    }

    pub async fn disconnect_connection(connection_id: WsConnectionId) {
        if let Err(err) = handle::Handle::mihomo()
            .disconnect(connection_id, Some(MIHOMO_WS_STREAM_CLOSE_CODE))
            .await
        {
            logging!(debug, Type::Tray, "断开 Mihomo WebSocket 连接失败: {err}");
        }
    }
}
/// One decoded snapshot. Rows are shared with the table's live and closed transfers.
pub(crate) struct ConnectionFrame {
    pub(crate) download_total: u64,
    pub(crate) upload_total: u64,
    pub(crate) connections: Vec<Arc<Connection>>,
    pub(crate) received_at: std::time::Instant,
}

impl Default for ConnectionFrame {
    fn default() -> Self {
        Self {
            download_total: 0,
            upload_total: 0,
            connections: Vec::new(),
            received_at: std::time::Instant::now(),
        }
    }
}

impl From<Connections> for ConnectionFrame {
    fn from(frame: Connections) -> Self {
        Self {
            download_total: frame.download_total,
            upload_total: frame.upload_total,
            connections: frame
                .connections
                .unwrap_or_default()
                .into_iter()
                .map(Arc::new)
                .collect(),
            received_at: std::time::Instant::now(),
        }
    }
}

#[derive(Default)]
struct Audience {
    readers: Vec<async_channel::Sender<Arc<ConnectionFrame>>>,
    /// Shown to a new reader until the next frame. Empty while the socket is down.
    latest: Option<Arc<ConnectionFrame>>,
}

impl Audience {
    fn join(&mut self) -> async_channel::Receiver<Arc<ConnectionFrame>> {
        let (sender, receiver) = async_channel::bounded(4);
        if let Some(latest) = &self.latest {
            // The channel is new, so it has room.
            let _ = sender.try_send(Arc::clone(latest));
        }
        self.readers.retain(|reader| !reader.is_closed());
        self.readers.push(sender);
        receiver
    }
}

pub(crate) struct Feed {
    audience: Arc<Mutex<Audience>>,
    worker: tokio::task::AbortHandle,
}

impl Drop for Feed {
    fn drop(&mut self) {
        // Also interrupts connection setup, a blocked send, an idle socket or backoff.
        self.worker.abort();
    }
}

pub(crate) struct ConnectionStream {
    receiver: async_channel::Receiver<Arc<ConnectionFrame>>,
    _feed: Arc<Feed>,
}

impl ConnectionStream {
    pub(crate) async fn recv(&self) -> Option<Arc<ConnectionFrame>> {
        self.receiver.recv().await.ok()
    }
}

static CONNECTIONS: Mutex<Weak<Feed>> = Mutex::new(Weak::new());

pub(crate) fn connections() -> ConnectionStream {
    subscribe(&CONNECTIONS, || async {
        handle::Handle::mihomo().stream("/connections").await
    })
}

pub(crate) fn subscribe<F>(hub: &Mutex<Weak<Feed>>, connect: impl FnMut() -> F + Send + 'static) -> ConnectionStream
where
    F: Future<Output = phoenix_mihomo::Result<mpsc::Receiver<Connections>>> + Send + 'static,
{
    let mut slot = hub.lock();
    let (feed, receiver) = if let Some(feed) = slot.upgrade() {
        let receiver = feed.audience.lock().join();
        (feed, receiver)
    } else {
        let mut audience = Audience::default();
        let receiver = audience.join();
        let audience = Arc::new(Mutex::new(audience));
        let worker = tokio::spawn(pump_connections(Arc::clone(&audience), connect)).abort_handle();
        let feed = Arc::new(Feed { audience, worker });
        *slot = Arc::downgrade(&feed);
        (feed, receiver)
    };
    drop(slot);
    ConnectionStream { receiver, _feed: feed }
}

async fn pump_connections<F>(audience: Arc<Mutex<Audience>>, mut connect: impl FnMut() -> F + Send)
where
    F: Future<Output = phoenix_mihomo::Result<mpsc::Receiver<Connections>>> + Send + 'static,
{
    let mut backoff = Duration::from_millis(300);
    loop {
        match connect().await {
            Ok(mut socket) => {
                while let Some(frame) = socket.recv().await {
                    backoff = Duration::from_millis(300);
                    let frame = Arc::new(ConnectionFrame::from(frame));
                    // Bound the backlog without skipping short-lived connections in the ledger.
                    let outputs = {
                        let mut audience = audience.lock();
                        audience.latest = Some(Arc::clone(&frame));
                        audience.readers.retain(|reader| !reader.is_closed());
                        audience.readers.clone()
                    };
                    for output in outputs {
                        let _ = output.send(Arc::clone(&frame)).await;
                    }
                }
                audience.lock().latest = None;
            }
            Err(err) => logging!(debug, Type::Core, "Could not subscribe to /connections: {err}"),
        }
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(Duration::from_secs(5));
    }
}

#[cfg(test)]
mod tests {
    use super::{Connections, Duration, Mutex, Weak, mpsc, subscribe};
    use std::sync::Arc;

    #[tokio::test(start_paused = true)]
    async fn subscribers_share_frames_and_last_drop_stops_an_idle_socket() -> anyhow::Result<()> {
        let hub = Mutex::new(Weak::new());
        let (opened, mut sockets) = mpsc::unbounded_channel();
        let connect = move || {
            let (send, recv) = mpsc::channel(1);
            let _ = opened.send(send);
            std::future::ready(Ok(recv))
        };
        let first = subscribe(&hub, connect.clone());
        let second = subscribe(&hub, connect.clone());
        let socket = sockets.recv().await.ok_or_else(|| anyhow::anyhow!("no socket"))?;
        socket.send(Connections::default()).await?;
        let a = first.recv().await.ok_or_else(|| anyhow::anyhow!("first dropped"))?;
        let b = second.recv().await.ok_or_else(|| anyhow::anyhow!("second dropped"))?;
        assert!(Arc::ptr_eq(&a, &b));
        assert!(sockets.is_empty());

        // A late subscriber gets the last frame without waiting for the next one, and only once.
        let mut late = subscribe(&hub, connect.clone());
        let shown = late.receiver.try_recv()?;
        assert!(Arc::ptr_eq(&a, &shown));
        assert!(late.receiver.try_recv().is_err());

        drop(first);
        socket.send(Connections::default()).await?;
        let b = second.recv().await.ok_or_else(|| anyhow::anyhow!("second dropped"))?;
        let next = late.recv().await.ok_or_else(|| anyhow::anyhow!("late dropped"))?;
        assert!(Arc::ptr_eq(&b, &next) && !Arc::ptr_eq(&a, &next));

        // Nothing stale is shown once the socket is gone.
        drop(socket);
        let socket = sockets.recv().await.ok_or_else(|| anyhow::anyhow!("no reconnect"))?;
        late = subscribe(&hub, connect.clone());
        assert!(late.receiver.try_recv().is_err());
        drop(late);
        drop(second);
        tokio::time::timeout(Duration::from_secs(1), socket.closed()).await?;
        let _next = subscribe(&hub, connect);
        assert!(sockets.recv().await.is_some());
        Ok(())
    }
}
