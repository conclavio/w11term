use super::*;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::num::NonZeroU64;
use w11term::control::{LocalForwardOperation, LocalForwardReply, LocalForwardTarget};

fn saved_forward<'a>(source: &'a Source, name: &str) -> Result<&'a LocalForwardPreset> {
    let name = name.trim();
    ensure!(!name.is_empty(), "Enter a saved forward name");
    let Source::Ssh(options) = source else {
        anyhow::bail!("The pane has no saved SSH forwards");
    };
    let mut matching = options
        .local_forwards
        .iter()
        .filter(|preset| preset.display_name() == Some(name));
    let preset = matching
        .next()
        .with_context(|| format!("No saved forward named {name:?} in this pane"))?;
    ensure!(
        matching.all(|other| other.ports() == preset.ports()),
        "Multiple saved forwards are named {name:?}. Use the port numbers to select one."
    );
    Ok(preset)
}

fn forward_receipt(
    id: u64,
    name: Option<&str>,
    (local_port, remote_port): (u16, u16),
    stopping: bool,
    status: LocalForwardStatus,
) -> Value {
    json!({
        "id": id,
        "name": name,
        "local_port": local_port,
        "remote_port": remote_port,
        "local_address": windows_address(local_port),
        "remote_address": format!("127.0.0.1:{remote_port}"),
        "stopping": stopping,
        "active_clients": status.active_clients,
        "last_error": status.last_error,
    })
}

fn ready_receipt(origin: Origin, forward: Value) -> LocalForwardReply {
    LocalForwardReply::Ready(json!({
        "pane": origin.pane,
        "connection_generation": origin.generation,
        "forward": forward,
    }))
}

impl Route {
    fn control_receipt(&self, source: &Source, status: LocalForwardStatus) -> Value {
        forward_receipt(
            self.id,
            self.preset_name(source),
            (self.handle.local_port(), self.handle.remote_port()),
            self.stopping,
            status,
        )
    }

    fn control_reply(
        &self,
        pane: u64,
        source: &Source,
        status: LocalForwardStatus,
    ) -> LocalForwardReply {
        ready_receipt(
            Origin {
                pane,
                generation: self.generation,
            },
            self.control_receipt(source, status),
        )
    }
}

impl automatic::Ready {
    fn control_reply(self) -> LocalForwardReply {
        ready_receipt(
            self.owner.origin,
            forward_receipt(
                self.owner.id,
                self.owner.name.as_deref(),
                (self.local, self.remote),
                false,
                self.status,
            ),
        )
    }
}

impl Routes {
    fn ready_reply(
        &self,
        session: &Session,
        origin: Origin,
        source: &Source,
        local_port: u16,
        remote_port: Option<u16>,
    ) -> Option<LocalForwardReply> {
        self.entries
            .iter()
            .filter(|route| {
                route.generation == origin.generation
                    && route.handle.local_port() == local_port
                    && remote_port.is_none_or(|port| route.handle.remote_port() == port)
                    && !route.stopping
            })
            .find_map(|route| {
                let status = route.handle.status();
                status
                    .running
                    .then(|| route.control_reply(origin.pane, source, status))
            })
            .or_else(|| {
                self.shared_forward(session, origin.generation, source, local_port, remote_port)
                    .map(automatic::Ready::control_reply)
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
        // Authentication can change on the SSH worker while the UI samples it.
        let connection_changes = matches!(operation, LocalForwardOperation::Wait { .. })
            .then(|| tab.session.ssh_connection_changes());
        let origin =
            Origin::from_tab(tab).context("The pane does not have a connected SSH shell")?;
        let generation = origin.generation;
        ensure!(
            connection_generation.is_none_or(|expected| expected.get() == generation),
            "The SSH connection generation changed. Use list to get the current generation."
        );
        let routes = &mut tab.forwards;
        let source = &tab.source;
        let result = match operation {
            LocalForwardOperation::List => {
                let forwards: Vec<_> = routes
                    .entries
                    .iter()
                    .filter(|route| route.generation == generation)
                    .filter_map(|route| {
                        let status = route.handle.status();
                        status
                            .running
                            .then(|| route.control_receipt(source, status))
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
            LocalForwardOperation::Wait { target, .. } => {
                let (local_port, remote_port) = match target {
                    LocalForwardTarget::Port(port) => (port.get(), None),
                    LocalForwardTarget::Name(name) => {
                        let (local, remote) = saved_forward(source, &name)?.ports();
                        (local, Some(remote))
                    }
                };
                if let Some(reply) =
                    routes.ready_reply(&tab.session, origin, source, local_port, remote_port)
                {
                    return Ok(reply);
                }
                if let Some((_, error)) =
                    routes
                        .automatic_errors(generation)
                        .find(|((local, remote), _)| {
                            *local == local_port && remote_port.is_none_or(|port| *remote == port)
                        })
                {
                    anyhow::bail!("{error}");
                }
                return Ok(LocalForwardReply::Waiting {
                    generation: NonZeroU64::new(generation)
                        .context("SSH connection has no generation")?,
                    routes: routes.watch_readiness(),
                    connection: connection_changes
                        .expect("forward wait subscribes before reading the connection"),
                });
            }
            LocalForwardOperation::Start {
                local_port,
                remote_port,
            } => {
                let local = local_port.map_or(0, NonZeroU16::get);
                let route = routes.start(&tab.session, generation, local, remote_port.get())?;
                route.control_reply(pane, source, route.handle.status())
            }
            LocalForwardOperation::StartSaved { name } => {
                let preset = saved_forward(source, &name)?;
                let (local, remote) = preset.ports();
                if let Some(reply) =
                    routes.ready_reply(&tab.session, origin, source, local, Some(remote))
                {
                    return Ok(reply);
                }
                let route = routes.start_saved(&tab.session, origin, preset)?;
                route.control_reply(pane, source, route.handle.status())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_forward_receipt_uses_the_listener_owner_and_metadata() {
        let ready = automatic::Ready {
            owner: automatic::Owner {
                origin: Origin {
                    pane: 9,
                    generation: 13,
                },
                id: 42,
                name: Some("Dev dashboard".into()),
            },
            status: LocalForwardStatus {
                running: true,
                active_clients: 2,
                last_error: Some("A previous SSH channel closed".into()),
            },
            local: 18080,
            remote: 8080,
        };
        let LocalForwardReply::Ready(receipt) = ready.control_reply() else {
            panic!("expected a ready receipt for the listener owner");
        };
        assert_eq!(
            receipt,
            json!({
                "pane": 9,
                "connection_generation": 13,
                "forward": {
                    "id": 42,
                    "name": "Dev dashboard",
                    "local_port": 18080,
                    "remote_port": 8080,
                    "local_address": "127.0.0.1:18080",
                    "remote_address": "127.0.0.1:8080",
                    "stopping": false,
                    "active_clients": 2,
                    "last_error": "A previous SSH channel closed",
                },
            }),
        );
    }

    #[test]
    fn resolving_a_saved_forward_matches_its_exact_name_and_rejects_distinct_pairs() {
        let source = Source::Ssh(
            serde_json::from_value(json!({
                "host": "host", "user": "dev", "auth": "none",
                "local_forwards": [
                    {"local_port": 15432, "remote_port": 5432, "name": "Database"},
                    {"local_port": 18080, "remote_port": 8080, "name": "Dev dashboard"},
                    {"local_port": 18080, "remote_port": 8080, "name": "Dev dashboard"},
                    {"local_port": 18081, "remote_port": 8081, "name": "Database"},
                ],
            }))
            .unwrap(),
        );
        assert_eq!(
            saved_forward(&source, "Dev dashboard").unwrap().ports(),
            (18080, 8080)
        );
        assert!(
            saved_forward(&source, "dev dashboard")
                .unwrap_err()
                .to_string()
                .contains("No saved forward named")
        );
        assert!(
            saved_forward(&source, "Database")
                .unwrap_err()
                .to_string()
                .contains("Multiple saved forwards")
        );
    }
}
