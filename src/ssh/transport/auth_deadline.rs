use anyhow::Result;
use std::{future::Future, time::Duration};
use tokio::time::{Instant, timeout};

const AUTH_IO_TIMEOUT: Duration = Duration::from_secs(60);

/// One budget for an endpoint's SSH authentication exchanges and agent I/O.
/// Calls that wait for a human answer run outside this budget.
pub(in crate::ssh) struct AuthBudget {
    remaining: Duration,
}

impl Default for AuthBudget {
    fn default() -> Self {
        Self::new(AUTH_IO_TIMEOUT)
    }
}

impl AuthBudget {
    pub(super) fn new(remaining: Duration) -> Self {
        Self { remaining }
    }

    pub(super) async fn wait<T, E>(
        &mut self,
        operation: &'static str,
        work: impl Future<Output = Result<T, E>>,
    ) -> Result<T>
    where
        E: Into<anyhow::Error>,
    {
        if self.remaining.is_zero() {
            return Err(AuthTimeout(operation).into());
        }
        let started = Instant::now();
        let result = timeout(self.remaining, work).await;
        self.remaining = self.remaining.saturating_sub(started.elapsed());
        result
            .map_err(|_| AuthTimeout(operation))?
            .map_err(Into::into)
    }
}

#[derive(Debug)]
pub(super) struct AuthTimeout(&'static str);

impl std::fmt::Display for AuthTimeout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SSH authentication timed out while {}", self.0)
    }
}

impl std::error::Error for AuthTimeout {}
