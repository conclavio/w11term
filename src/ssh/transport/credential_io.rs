use super::stop;
use crate::ssh::sharing::NETWORK;
use anyhow::{Context, Result};
use std::{
    path::Path,
    sync::{Arc, LazyLock},
    time::Duration,
};
use tokio::{sync::Semaphore, task::JoinSet};

const MAX_CREDENTIAL_FILE_READS: usize = 4;
const CREDENTIAL_FILE_TIMEOUT: Duration = Duration::from_secs(15);
static CREDENTIAL_FILE_SLOTS: LazyLock<Arc<Semaphore>> =
    LazyLock::new(|| Arc::new(Semaphore::new(MAX_CREDENTIAL_FILE_READS)));

pub(super) async fn load<T: Send + 'static>(
    path: &Path,
    description: &str,
    operation: impl FnOnce(&Path) -> Result<T> + Send + 'static,
) -> Result<T> {
    let file = path.to_owned();
    run(
        Arc::clone(&CREDENTIAL_FILE_SLOTS),
        CREDENTIAL_FILE_TIMEOUT,
        move || operation(&file),
    )
    .await
    .map_err(|error| stop(format!("{description} {}: {error:#}", path.display())))
}

async fn run<T: Send + 'static>(
    slots: Arc<Semaphore>,
    budget: Duration,
    operation: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tokio::time::timeout(budget, async move {
        let permit = slots
            .acquire_owned()
            .await
            .context("SSH credential file reader is unavailable")?;
        // The process runtime owns the blocking task so a pane can close even
        // while Windows is waiting on a file. Dropping the JoinSet requests
        // cancellation. A running read keeps its permit until it returns.
        let mut task = JoinSet::new();
        task.spawn_blocking_on(
            move || {
                let _permit = permit;
                operation()
            },
            NETWORK.handle(),
        );
        task.join_next()
            .await
            .context("SSH credential file worker returned no result")?
            .context("SSH credential file worker failed")?
    })
    .await
    .context("SSH credential file read timed out")?
}

#[cfg(test)]
mod tests;
