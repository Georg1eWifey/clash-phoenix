use std::future::Future;
use tokio::{runtime::Handle, task::JoinHandle};

pub struct AsyncHandler;

static RUNTIME: std::sync::OnceLock<Handle> = std::sync::OnceLock::new();

impl AsyncHandler {
    pub(crate) fn init(handle: Handle) {
        let _ = RUNTIME.set(handle);
    }

    fn runtime() -> &'static Handle {
        #[allow(clippy::expect_used)]
        RUNTIME
            .get()
            .expect("the desktop runtime must be initialized before startup")
    }

    pub(crate) fn start_driver<H>((handle, driver): (H, impl Future<Output = ()> + Send + 'static)) -> H {
        Self::spawn(move || driver);
        handle
    }

    #[inline]
    #[track_caller]
    pub fn spawn<F, Fut>(f: F) -> JoinHandle<()>
    where
        F: FnOnce() -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        Handle::try_current()
            .unwrap_or_else(|_| Self::runtime().clone())
            .spawn(f())
    }

    #[inline]
    #[track_caller]
    pub fn spawn_blocking<T, F>(f: F) -> JoinHandle<T>
    where
        F: FnOnce() -> T + Send + 'static,
        T: Send + 'static,
    {
        Handle::try_current()
            .unwrap_or_else(|_| Self::runtime().clone())
            .spawn_blocking(f)
    }

    #[inline]
    #[track_caller]
    pub fn block_on<Fut>(fut: Fut) -> Fut::Output
    where
        Fut: Future + Send + 'static,
    {
        Self::runtime().block_on(fut)
    }
}
