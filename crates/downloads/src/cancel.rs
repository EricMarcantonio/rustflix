//! Cooperative cancellation primitive owned by this crate.
//!
//! `tokio-util` is not a dependency, so cancellation is built on `tokio::sync::watch`: the token
//! is a cheap clonable handle, `cancel()` is synchronous and idempotent, and
//! [`CancelToken::cancelled`] is a future that resolves as soon as the flag flips — including
//! when the flag flipped before the waiter subscribed.

use tokio::sync::watch;

/// Clonable cancellation handle handed to a transfer and stored next to a job.
#[derive(Clone, Debug)]
pub struct CancelToken {
    flag: watch::Sender<bool>,
}

impl CancelToken {
    /// Creates a token that is not yet cancelled.
    pub fn new() -> Self {
        let (flag, _receiver) = watch::channel(false);
        Self { flag }
    }

    /// Requests cancellation. Idempotent and safe to call from any task.
    pub fn cancel(&self) {
        self.flag.send_replace(true);
    }

    /// Whether cancellation was already requested.
    pub fn is_cancelled(&self) -> bool {
        *self.flag.borrow()
    }

    /// Resolves once cancellation is requested (immediately when it already happened).
    pub async fn cancelled(&self) {
        if self.is_cancelled() {
            return;
        }
        let mut receiver = self.flag.subscribe();
        // `wait_for` marks the current value as seen, so re-check after subscribing would be a
        // race; instead we accept an error (sender gone) as "no cancellation will arrive".
        let _ = receiver.wait_for(|cancelled| *cancelled).await;
    }
}

impl Default for CancelToken {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test]
    async fn cancelled_resolves_after_cancel() {
        let token = CancelToken::new();
        assert!(!token.is_cancelled());
        let waiter = token.clone();
        let handle = tokio::spawn(async move { waiter.cancelled().await });
        token.cancel();
        tokio::time::timeout(Duration::from_secs(1), handle)
            .await
            .expect("waiter resolves")
            .expect("waiter task joins");
        assert!(token.is_cancelled());
    }

    #[tokio::test]
    async fn cancelled_returns_immediately_when_already_cancelled() {
        let token = CancelToken::new();
        token.cancel();
        tokio::time::timeout(Duration::from_secs(1), token.cancelled())
            .await
            .expect("already-cancelled token resolves immediately");
    }
}
