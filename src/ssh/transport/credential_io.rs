use super::stop;
use crate::{credential_vault::VAULT_SLOT, ssh::sharing::NETWORK};
use anyhow::{Context, Result, ensure};
use std::{
    path::Path,
    sync::{Arc, LazyLock},
    time::Duration,
};
use tokio::{
    sync::{Semaphore, oneshot},
    task::JoinSet,
};

const MAX_CREDENTIAL_FILE_READS: usize = 4;
const CREDENTIAL_FILE_TIMEOUT: Duration = Duration::from_secs(15);
static CREDENTIAL_FILE_SLOTS: LazyLock<Arc<Semaphore>> =
    LazyLock::new(|| Arc::new(Semaphore::new(MAX_CREDENTIAL_FILE_READS)));
static TRUST_SLOTS: LazyLock<Arc<Semaphore>> = LazyLock::new(|| Arc::new(Semaphore::new(4)));

pub(super) async fn vault<T: Send + 'static>(
    operation: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    guarded(
        Arc::clone(&VAULT_SLOT),
        CREDENTIAL_FILE_TIMEOUT,
        move |_| operation(),
    )
    .await
    .context("Accessing Windows Credential Manager")
}

pub(super) async fn trust_store<T: Send + 'static>(
    operation: impl FnOnce(&dyn Fn() -> Result<()>) -> Result<T> + Send + 'static,
) -> Result<T> {
    guarded(Arc::clone(&TRUST_SLOTS), CREDENTIAL_FILE_TIMEOUT, operation).await
}

async fn guarded<T: Send + 'static>(
    slots: Arc<Semaphore>,
    budget: Duration,
    operation: impl FnOnce(&dyn Fn() -> Result<()>) -> Result<T> + Send + 'static,
) -> Result<T> {
    let (worker, _lifetime) = oneshot::channel::<()>();
    let deadline = std::time::Instant::now() + budget;
    run(slots, budget, move || {
        let check = || {
            ensure!(
                !worker.is_closed() && std::time::Instant::now() < deadline,
                "SSH storage request expired"
            );
            Ok(())
        };
        // Dropping the waiter cannot stop a running blocking task. Check when
        // admitted and again after potentially slow reads before any commit.
        check()?;
        operation(&check)
    })
    .await
}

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
            .context("SSH storage worker is unavailable")?;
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
            .context("SSH storage worker returned no result")?
            .context("SSH storage worker failed")?
    })
    .await
    .context("SSH storage operation timed out")?
}

#[cfg(test)]
mod tests;
