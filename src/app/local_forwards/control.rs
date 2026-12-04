use super::*;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::num::NonZeroU64;
use w11term::control::{LocalForwardOperation, LocalForwardReply};

impl Route {
    fn control_receipt(&self, status: LocalForwardStatus) -> Value {
        let local_port = self.handle.local_port();
        let remote_port = self.handle.remote_port();
        json!({
            "id": self.id,
            "local_port": local_port,
            "remote_port": remote_port,
            "local_address": windows_address(local_port),
            "remote_address": format!("127.0.0.1:{remote_port}"),
            "stopping": self.stopping,
            "active_clients": status.active_clients,
            "last_error": status.last_error,
        })
    }
}

impl TerminalApp {
    pub(in crate::app) fn control_local_forward(
        &mut self,
        pane: u64,
        connection_generation: Option<NonZeroU64>,
        operation: LocalForwardOperation,
        ctx: &ComponentContext<Self>,
    ) -> Result<LocalForwardReply> {
        let id = self.tab_for_pane(pane).context("The pane is closed")?;
        let Some(Page::Terminal(tab)) = self.tabs.get_mut(id).map(|entry| &mut entry.page) else {
            anyhow::bail!("Select a connected SSH pane");
        };
        let origin =
            Origin::from_tab(tab).context("The pane does not have a connected SSH shell")?;
        let generation = origin.generation;
        ensure!(
            connection_generation.is_none_or(|expected| expected.get() == generation),
            "The SSH connection generation changed. Use list to get the current generation."
        );
        let routes = &mut tab.forwards;
        let result = match operation {
            LocalForwardOperation::List => {
                let forwards: Vec<_> = routes
                    .entries
                    .iter()
                    .filter(|route| route.generation == generation)
                    .filter_map(|route| {
                        let status = route.handle.status();
                        status.running.then(|| route.control_receipt(status))
                    })
                    .collect();
                let automatic_errors: Vec<_> = routes
                    .automatic_errors(generation)
                    .map(|(&(local_port, remote_port), error)| {
                        json!({
                            "local_port": local_port,
                            "remote_port": remote_port,
                            "error": error,
                        })
                    })
                    .collect();
                return Ok(LocalForwardReply::Ready(json!({
                    "pane": pane,
                    "connection_generation": generation,
                    "forwards": forwards,
                    "automatic_errors": automatic_errors,
                })));
            }
            LocalForwardOperation::Start {
                local_port,
                remote_port,
            } => {
                let local = local_port.map_or(0, NonZeroU16::get);
                let route = routes.start(&tab.session, generation, local, remote_port.get())?;
                LocalForwardReply::Ready(json!({
                    "pane": pane,
                    "connection_generation": generation,
                    "forward": route.control_receipt(route.handle.status()),
                }))
            }
            LocalForwardOperation::Stop { forward_id } => {
                let route = routes
                    .entries
                    .iter_mut()
                    .find(|route| {
                        route.id == forward_id.get()
                            && route.generation == generation
                            && route.handle.status().running
                    })
                    .with_context(|| {
                        format!("No active local forward {forward_id} in pane {pane}")
                    })?;
                let status = route.handle.subscribe();
                route.stop();
                LocalForwardReply::Stopping {
                    receipt: json!({
                        "pane": pane,
                        "connection_generation": generation,
                        "forward_id": forward_id,
                        "stopped": true,
                    }),
                    status,
                }
            }
        };
        self.watch_forward_panel(ctx);
        Ok(result)
    }
}
