use super::{Registry, TIMEOUT, UiRequest};
use crate::ssh::LocalForwardStatus;
use anyhow::{Context, Result};
use serde_json::Value;
use std::num::{NonZeroU16, NonZeroU64};
use tokio::{
    sync::{oneshot, watch},
    time::{Instant, timeout_at},
};

#[derive(Clone, Copy, Debug)]
pub enum LocalForwardOperation {
    List,
    Start {
        local_port: Option<NonZeroU16>,
        remote_port: NonZeroU16,
    },
    Stop {
        forward_id: NonZeroU64,
    },
}

#[derive(Debug)]
pub enum LocalForwardReply {
    Ready(Value),
    Stopping {
        receipt: Value,
        status: watch::Receiver<LocalForwardStatus>,
    },
}

impl Registry {
    pub(super) async fn local_forward(
        &self,
        pane: u64,
        connection_generation: Option<NonZeroU64>,
        operation: LocalForwardOperation,
    ) -> Result<Value> {
        let deadline = Instant::now() + TIMEOUT;
        let (reply, response) = oneshot::channel();
        self.post_pane_request(
            pane,
            UiRequest::LocalForward {
                pane,
                connection_generation,
                operation,
                reply,
            },
        );
        let response = timeout_at(deadline, response)
            .await
            .context(
                "Local forward request timed out. Use list-local-forwards to check its state.",
            )?
            .context("GUI is closed")?
            .map_err(anyhow::Error::msg)?;
        match response {
            LocalForwardReply::Ready(value) => Ok(value),
            LocalForwardReply::Stopping {
                receipt,
                mut status,
            } => {
                timeout_at(deadline, status.wait_for(|status| !status.running))
                    .await
                    .context("Timed out waiting for the local listener and clients to close")?
                    .context("Lost the local listener before confirming closure")?;
                Ok(receipt)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::control::Request;
    use serde_json::json;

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
}
