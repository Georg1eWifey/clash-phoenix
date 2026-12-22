use std::{future::Future, time::Duration};

use gpui::Context;
use tokio::sync::mpsc::UnboundedSender;

use crate::core::updater::DownloadEvent;

const PROGRESS_FLUSH_INTERVAL: Duration = Duration::from_millis(80);

enum StreamMessage<T> {
    Event(DownloadEvent),
    Done(anyhow::Result<T>),
}

/// Run a Tokio async operation that streams [`DownloadEvent`] updates and deliver
/// throttled progress events and the final outcome back to the owning GPUI entity.
pub(super) fn run_download_stream<V, T, Fut>(
    cx: &Context<V>,
    work: impl FnOnce(UnboundedSender<DownloadEvent>) -> Fut + Send + 'static,
    mut on_event: impl FnMut(&mut V, DownloadEvent, &mut Context<V>) + 'static,
    on_done: impl FnOnce(&mut V, anyhow::Result<T>, &mut Context<V>) + 'static,
) where
    V: 'static,
    T: Send + 'static,
    Fut: Future<Output = anyhow::Result<T>> + Send + 'static,
{
    let (ui_tx, ui_rx) = async_channel::unbounded::<StreamMessage<T>>();
    let (event_tx, mut event_rx) = tokio::sync::mpsc::unbounded_channel::<DownloadEvent>();

    tokio::spawn(Box::pin(async move {
        let mut operation = Box::pin(work(event_tx));
        let mut events_open = true;
        let mut pending_bytes: usize = 0;
        let mut last_flush = tokio::time::Instant::now();

        let result = loop {
            tokio::select! {
                biased;
                res = &mut operation => {
                    drain_pending_events(&mut event_rx, &mut pending_bytes, &ui_tx).await;
                    break res;
                }
                maybe_event = event_rx.recv(), if events_open => {
                    match maybe_event {
                        Some(event) => {
                            forward_event(
                                event,
                                &mut pending_bytes,
                                &mut last_flush,
                                &ui_tx,
                            ).await;
                        }
                        None => {
                            events_open = false;
                            flush_bytes(&mut pending_bytes, &ui_tx).await;
                        }
                    }
                }
            }
        };

        let _ = ui_tx.send(StreamMessage::Done(result)).await;
    }));

    cx.spawn(async move |this, cx| {
        let mut on_done = Some(on_done);
        while let Ok(message) = ui_rx.recv().await {
            match message {
                StreamMessage::Event(event) => {
                    if this
                        .update(cx, |view, cx| {
                            on_event(view, event, cx);
                            cx.notify();
                        })
                        .is_err()
                    {
                        return;
                    }
                }
                StreamMessage::Done(result) => {
                    if let Some(done) = on_done.take() {
                        let _ = this.update(cx, |view, cx| {
                            done(view, result, cx);
                            cx.notify();
                        });
                    }
                    return;
                }
            }
        }

        if let Some(done) = on_done.take() {
            let _ = this.update(cx, |view, cx| {
                done(view, Err(anyhow::anyhow!("download task terminated unexpectedly")), cx);
                cx.notify();
            });
        }
    })
    .detach();
}

async fn flush_bytes<T>(pending_bytes: &mut usize, ui_tx: &async_channel::Sender<StreamMessage<T>>) {
    if *pending_bytes > 0 {
        let chunk_length = *pending_bytes;
        *pending_bytes = 0;
        let _ = ui_tx
            .send(StreamMessage::Event(DownloadEvent::Progress { chunk_length }))
            .await;
    }
}

async fn forward_event<T>(
    event: DownloadEvent,
    pending_bytes: &mut usize,
    last_flush: &mut tokio::time::Instant,
    ui_tx: &async_channel::Sender<StreamMessage<T>>,
) {
    match event {
        DownloadEvent::Progress { chunk_length } => {
            *pending_bytes = pending_bytes.saturating_add(chunk_length);
            if last_flush.elapsed() >= PROGRESS_FLUSH_INTERVAL {
                flush_bytes(pending_bytes, ui_tx).await;
                *last_flush = tokio::time::Instant::now();
            }
        }
        other => {
            flush_bytes(pending_bytes, ui_tx).await;
            *last_flush = tokio::time::Instant::now();
            let _ = ui_tx.send(StreamMessage::Event(other)).await;
        }
    }
}

async fn drain_pending_events<T>(
    event_rx: &mut tokio::sync::mpsc::UnboundedReceiver<DownloadEvent>,
    pending_bytes: &mut usize,
    ui_tx: &async_channel::Sender<StreamMessage<T>>,
) {
    while let Ok(event) = event_rx.try_recv() {
        match event {
            DownloadEvent::Progress { chunk_length } => {
                *pending_bytes = pending_bytes.saturating_add(chunk_length);
            }
            other => {
                flush_bytes(pending_bytes, ui_tx).await;
                let _ = ui_tx.send(StreamMessage::Event(other)).await;
            }
        }
    }
    flush_bytes(pending_bytes, ui_tx).await;
}
