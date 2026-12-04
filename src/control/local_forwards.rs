use super::{Registry, TIMEOUT, UiRequest};
use crate::ssh::LocalForwardStatus;
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{
    num::{NonZeroU16, NonZeroU64},
    time::Duration,
};
use tokio::{
    sync::{oneshot, watch},
    time::{Instant, timeout_at},
};

#[derive(Clone, Debug)]
pub enum LocalForwardTarget {
    Port(NonZeroU16),
    Name(String),
}

#[derive(Clone, Debug)]
pub enum LocalForwardOperation {
    List,
    Start {
        local_port: Option<NonZeroU16>,
        remote_port: NonZeroU16,
    },
    StartSaved {
        name: String,
    },
    Stop {
        forward_id: NonZeroU64,
    },
    Wait {
        target: LocalForwardTarget,
        timeout_seconds: u64,
    },
}

#[derive(Debug)]
pub enum LocalForwardReply {
    Ready(Value),
    Stopping {
        receipt: Value,
        status: watch::Receiver<LocalForwardStatus>,
    },
    Waiting {
        generation: NonZeroU64,
        routes: watch::Receiver<()>,
        connection: watch::Receiver<()>,
    },
}

impl Registry {
    pub(super) async fn local_forward(
        &self,
        pane: u64,
        mut connection_generation: Option<NonZeroU64>,
        operation: LocalForwardOperation,
    ) -> Result<Value> {
        let (timeout, timeout_message) = match &operation {
            LocalForwardOperation::Wait {
                target,
                timeout_seconds,
            } => {
                ensure!(
                    (1..=3600).contains(timeout_seconds),
                    "wait timeout must be 1..=3600 seconds"
                );
                let target = match target {
                    LocalForwardTarget::Port(port) => format!("127.0.0.1:{port}"),
                    LocalForwardTarget::Name(name) => format!("{name:?}"),
                };
                (
                    Duration::from_secs(*timeout_seconds),
                    format!("Timed out waiting for local forward {target} in pane {pane}"),
                )
            }
            _ => (
                TIMEOUT,
                "Local forward request timed out. Use list-local-forwards to check its state."
                    .to_owned(),
            ),
        };
        let deadline = Instant::now() + timeout;
        loop {
            let (reply, response) = oneshot::channel();
            self.post_pane_request(
                pane,
                UiRequest::LocalForward {
                    pane,
                    connection_generation,
                    operation: operation.clone(),
                    reply,
                },
            );
            let response = timeout_at(deadline, response)
                .await
                .with_context(|| timeout_message.clone())?
                .context("GUI is closed")?
                .map_err(anyhow::Error::msg)?;
            match response {
                LocalForwardReply::Ready(value) => return Ok(value),
                LocalForwardReply::Stopping {
                    receipt,
                    mut status,
                } => {
                    timeout_at(deadline, status.wait_for(|status| !status.running))
                        .await
                        .context("Timed out waiting for the local listener and clients to close")?
                        .context("Lost the local listener before confirming closure")?;
                    return Ok(receipt);
                }
                LocalForwardReply::Waiting {
                    generation,
                    mut routes,
                    mut connection,
                } => {
                    // Keep the first authenticated generation even if the caller omitted it.
                    connection_generation = Some(generation);
                    timeout_at(deadline, async {
                        tokio::select! {
                            changed = routes.changed() => changed,
                            changed = connection.changed() => changed,
                        }
                    })
                    .await
                    .with_context(|| timeout_message.clone())?
                    .context("The pane closed while waiting for a local forward")?;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::control::{Registry, Request};
    use serde_json::json;
    use std::sync::Arc;

    #[test]
    fn the_pipe_rejects_invalid_ports_and_custom_bind_addresses() {
        for request in [
            json!({"verb":"start-local-forward","pane":1,"remote_port":0}),
            json!({"verb":"start-local-forward","pane":1,"remote_port":8000,"local_port":0}),
            json!({"verb":"start-local-forward","pane":1,"remote_port":8000,"bind_address":"0.0.0.0"}),
            json!({"verb":"stop-local-forward","pane":1,"forward_id":0}),
            json!({"verb":"list-local-forwards","pane":1,"connection_generation":0}),
        ] {
            assert!(serde_json::from_value::<Request>(request).is_err());
        }
    }

    #[tokio::test]
    async fn direct_requests_reject_mixed_named_and_numeric_selectors() {
        let registry = Registry::default();
        for request in [
            json!({"verb":"start-local-forward","pane":1,"name":"Dashboard","remote_port":8000}),
            json!({"verb":"start-local-forward","pane":1,"name":"Dashboard","local_port":18000}),
            json!({"verb":"wait-local-forward","pane":1,"name":"Dashboard","local_port":18000}),
        ] {
            let request = serde_json::from_value::<Request>(request).unwrap();
            let error = registry
                .execute(request, Arc::new(|_, _, _| unreachable!()))
                .await
                .unwrap_err();
            assert!(error.to_string().contains("saved forward name"));
        }
    }
}
