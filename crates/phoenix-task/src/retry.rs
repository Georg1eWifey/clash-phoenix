use std::{future::Future, num::NonZeroUsize, time::Duration};

#[derive(Clone, Copy, Debug)]
pub struct RetryPolicy {
    pub attempts: NonZeroUsize,
    delay: Duration,
    max_delay: Duration,
}

impl RetryPolicy {
    pub const fn fixed(attempts: NonZeroUsize, delay: Duration) -> Self {
        Self::exponential(attempts, delay, delay)
    }

    /// The delay doubles after every retry until it reaches `max_delay`.
    pub const fn exponential(attempts: NonZeroUsize, delay: Duration, max_delay: Duration) -> Self {
        Self {
            attempts,
            delay,
            max_delay,
        }
    }

    fn delays(self) -> impl Iterator<Item = Duration> {
        std::iter::successors(Some(self.delay), move |delay| {
            Some(delay.saturating_mul(2).min(self.max_delay))
        })
        .take(self.attempts.get() - 1)
    }
}

pub enum RetryError<E> {
    Retry(E),
    Stop(E),
}

impl<E> RetryError<E> {
    fn into_inner(self) -> E {
        match self {
            Self::Retry(error) | Self::Stop(error) => error,
        }
    }
}

pub async fn retry<T: Send, E: Send, Fut: Future<Output = Result<T, RetryError<E>>> + Send>(
    policy: RetryPolicy,
    mut operation: impl FnMut(usize) -> Fut + Send,
) -> Result<T, E> {
    let mut result = operation(0).await;
    for (index, delay) in policy.delays().enumerate() {
        if !matches!(result, Err(RetryError::Retry(_))) {
            break;
        }
        if !delay.is_zero() {
            tokio::time::sleep(delay).await;
        }
        result = operation(index + 1).await;
    }
    result.map_err(RetryError::into_inner)
}

pub async fn try_strategies<
    S: Copy + Send,
    T: Send,
    E: Send,
    Fut: Future<Output = Result<T, E>> + Send,
    const N: usize,
>(
    first: S,
    rest: [S; N],
    mut operation: impl FnMut(S) -> Fut + Send,
) -> Result<(S, T), E> {
    let mut result = operation(first).await.map(|value| (first, value));
    for strategy in rest {
        if result.is_ok() {
            break;
        }
        result = operation(strategy).await.map(|value| (strategy, value));
    }
    result
}

pub async fn retry_with_state<S: Send, T: Send, E: Send>(
    policy: RetryPolicy,
    mut state: S,
    mut operation: impl for<'a> FnMut(&'a mut S, usize) -> futures::future::BoxFuture<'a, Result<T, RetryError<E>>> + Send,
) -> Result<T, E> {
    let mut result = operation(&mut state, 0).await;
    for (index, delay) in policy.delays().enumerate() {
        if !matches!(result, Err(RetryError::Retry(_))) {
            break;
        }
        if !delay.is_zero() {
            tokio::time::sleep(delay).await;
        }
        result = operation(&mut state, index + 1).await;
    }
    result.map_err(RetryError::into_inner)
}

pub fn retry_sync<T, E>(
    policy: RetryPolicy,
    mut operation: impl FnMut(usize) -> Result<T, RetryError<E>>,
) -> Result<T, E> {
    let mut result = operation(0);
    for (index, delay) in policy.delays().enumerate() {
        if !matches!(result, Err(RetryError::Retry(_))) {
            break;
        }
        if !delay.is_zero() {
            std::thread::sleep(delay);
        }
        result = operation(index + 1);
    }
    result.map_err(RetryError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::ready;

    #[tokio::test(start_paused = true)]
    async fn retries_stop_at_success_terminal_error_or_attempt_limit() {
        let delay = Duration::from_millis(50);
        let policy = RetryPolicy::fixed(NonZeroUsize::MIN.saturating_add(2), delay);
        let started = tokio::time::Instant::now();
        let mut calls = 0;
        let success = retry(policy, |attempt| {
            calls += 1;
            ready(if attempt == 1 {
                Ok(7)
            } else {
                Err(RetryError::Retry(attempt))
            })
        })
        .await;
        assert_eq!((success, calls), (Ok(7), 2));
        assert_eq!(started.elapsed(), delay);
        calls = 0;
        let stopped = retry(policy, |_| {
            calls += 1;
            async move { Err::<(), _>(RetryError::Stop("terminal")) }
        })
        .await;
        assert_eq!((stopped, calls), (Err("terminal"), 1));
        assert_eq!(started.elapsed(), delay);
        calls = 0;
        let exhausted = retry(policy, |attempt| {
            calls += 1;
            async move { Err::<(), _>(RetryError::Retry(attempt)) }
        })
        .await;
        assert_eq!((exhausted, calls), (Err(2), 3));
        assert_eq!(started.elapsed(), delay * 3);
    }

    #[test]
    fn exponential_delays_double_up_to_the_limit() {
        let policy = RetryPolicy::exponential(
            NonZeroUsize::MIN.saturating_add(6),
            Duration::from_millis(100),
            Duration::from_secs(1),
        );
        let delays: Vec<_> = policy.delays().map(|delay| delay.as_millis()).collect();
        assert_eq!(delays, [100, 200, 400, 800, 1000, 1000]);
    }

    #[tokio::test]
    async fn strategies_preserve_order_and_the_last_failure() {
        let mut visited = Vec::new();
        let result = try_strategies("direct", ["clash", "system"], |strategy| {
            visited.push(strategy);
            async move { Err::<(), _>(strategy) }
        })
        .await;
        assert_eq!(result, Err("system"));
        assert_eq!(visited, ["direct", "clash", "system"]);
    }

    #[tokio::test]
    async fn stateful_and_sync_retries_preserve_progress_and_stop() {
        let policy = RetryPolicy::fixed(NonZeroUsize::MIN.saturating_add(2), Duration::ZERO);
        let result = retry_with_state(policy, Vec::new(), |visited, attempt| {
            Box::pin(async move {
                visited.push(attempt);
                (visited.len() == 3)
                    .then(|| visited.clone())
                    .ok_or(RetryError::Retry(()))
            })
        })
        .await;
        assert_eq!(result, Ok(vec![0, 1, 2]));
        let mut visited = Vec::new();
        let result = retry_sync(policy, |attempt| {
            visited.push(attempt);
            if attempt == 1 {
                Err::<(), _>(RetryError::Stop("terminal"))
            } else {
                Err(RetryError::Retry("retry"))
            }
        });
        assert_eq!(result, Err("terminal"));
        assert_eq!(visited, [0, 1]);
    }
}
