use arc_swap::ArcSwap;
use phoenix_mihomo::proxy_view::{ProxyViewProviderState, ProxyViewV1};
use std::sync::Arc;
use tokio::sync::OnceCell;

type Snapshot = OnceCell<Arc<ProxyViewV1>>;

/// Every editor captures the same cell until the underlying core data changes.
#[derive(Clone, Default)]
pub(super) struct ProxySource(Arc<ArcSwap<Snapshot>>);

#[derive(Clone)]
pub(super) struct ProxyRead(Arc<Snapshot>);

impl ProxySource {
    pub(super) fn read(&self) -> ProxyRead {
        let current = self.0.load_full();
        // Existing readers can use the proxy list. The next load retries missing providers.
        if current
            .get()
            .is_some_and(|view| view.provider_state == ProxyViewProviderState::Unavailable)
        {
            self.0.compare_and_swap(&current, Arc::default());
            return ProxyRead(self.0.load_full());
        }
        ProxyRead(current)
    }

    pub(super) fn invalidate(&self) {
        self.0.store(Arc::default());
    }

    pub(super) fn accepts(&self, read: &ProxyRead) -> bool {
        Arc::ptr_eq(&self.0.load(), &read.0)
    }
}

impl ProxyRead {
    pub(super) async fn load(&self) -> anyhow::Result<Arc<ProxyViewV1>> {
        self.load_with(crate::feat::get_proxy_view).await
    }

    async fn load_with<F>(&self, fetch: impl FnOnce() -> F) -> anyhow::Result<Arc<ProxyViewV1>>
    where
        F: Future<Output = anyhow::Result<ProxyViewV1>>,
    {
        self.0
            .get_or_try_init(|| async { fetch().await.map(Arc::new) })
            .await
            .map(Arc::clone)
    }
}

#[cfg(test)]
mod tests {
    use super::ProxySource;
    use phoenix_mihomo::proxy_view::{ProxyViewInput, ProxyViewProviderState};
    use std::{cell::Cell, sync::Arc};

    #[tokio::test]
    async fn incomplete_providers_are_retried_on_the_next_read() -> anyhow::Result<()> {
        let source = ProxySource::default();
        let fetch = |providers| async move {
            Ok(ProxyViewInput {
                runtime_group_order: Vec::new(),
                group_scopes: Default::default(),
                proxies: Default::default(),
                providers,
            }
            .into_view())
        };
        let first = source.read();
        let partial = first.load_with(|| fetch(None)).await?;
        assert_eq!(partial.provider_state, ProxyViewProviderState::Unavailable);
        assert!(source.accepts(&first));
        let retry = source.read();
        let full = retry.load_with(|| fetch(Some(Default::default()))).await?;
        assert_eq!(full.provider_state, ProxyViewProviderState::Ready);
        assert!(!source.accepts(&first));
        assert!(Arc::ptr_eq(&full, &source.read().load_with(|| fetch(None)).await?));
        Ok(())
    }

    #[tokio::test]
    async fn one_fetch_per_generation_and_old_replies_are_rejected() -> anyhow::Result<()> {
        let source = ProxySource::default();
        let calls = Cell::new(0);
        let fetch = || async {
            calls.set(calls.get() + 1);
            tokio::task::yield_now().await;
            Ok(ProxyViewInput {
                runtime_group_order: Vec::new(),
                group_scopes: Default::default(),
                proxies: Default::default(),
                providers: Some(Default::default()),
            }
            .into_view())
        };
        let home = source.read();
        let grid = source.read();
        let (a, b) = tokio::try_join!(home.load_with(fetch), grid.load_with(fetch))?;
        assert!(Arc::ptr_eq(&a, &b));
        assert_eq!(calls.get(), 1);
        assert!(source.accepts(&grid));
        source.invalidate();
        let pending = source.read();
        let (old, new) = tokio::join!(pending.load_with(fetch), async {
            source.invalidate();
            source.read().load_with(fetch).await
        });
        assert!(!source.accepts(&grid));
        assert!(!source.accepts(&pending));
        let current = source.read().load_with(fetch).await?;
        assert!(!Arc::ptr_eq(&old?, &current));
        assert!(Arc::ptr_eq(&new?, &current));
        assert_eq!(calls.get(), 3);
        Ok(())
    }
}
