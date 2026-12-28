use super::{
    ChangeOutcome, ControlAction, LogFollow, LogRange, RecentLogSnapshot, Target, snapshot_tail,
    triage,
};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use std::{collections::HashSet, time::Duration};
use tokio::sync::oneshot;

mod activity_filter;
mod build_cache_disk_usage;
mod compose_configuration;
mod compose_dependencies;
mod compose_logs;
mod compose_resources;
mod container_disk_usage;
mod disk_usage;
mod events;
mod filesystem_changes;
mod filter;
mod health;
mod image;
mod image_disk_usage;
mod inspect;
mod network;
mod processes;
mod restart;
mod usage;
mod volume;
mod volume_disk_usage;
pub use activity_filter::DockerActivityFilter;
pub use build_cache_disk_usage::DockerBuildCacheDiskUsage;
pub use compose_configuration::{ComposeConfiguration, ComposeConfigurationSource};
pub use compose_dependencies::{
    ComposeDependencies, ComposeDependency, ComposeDependencyReplica, ComposeReplicaSummary,
};
pub use compose_logs::{
    COMPOSE_LOG_CONTAINERS, COMPOSE_LOG_LINES, ComposeLogFailure, ComposeLogSnapshot,
    ComposeLogSource,
};
pub use compose_resources::{ComposeResourceUse, ComposeResources};
pub use container_disk_usage::{ContainerDiskRow, DockerContainerDiskUsage};
pub use disk_usage::DockerDiskUsage;
pub(super) use events::new_events_command;
pub use events::{
    ComposeActivityScope, ContainerEvent, ContainerEventsWindow, DockerEvent, DockerEventResource,
};
pub use filesystem_changes::{ContainerFilesystemChange, FilesystemChangeKind};
pub use filter::{ContainerFilter, ContainerFilterState};
pub use health::{ContainerHealthCheck, ContainerHealthChecks};
pub use image::{DockerImageConsumers, DockerImageDetails, DockerImageId, DockerImageRow};
pub use image_disk_usage::{DockerImageDiskUsage, ImageDiskRow};
pub use inspect::ContainerDetails;
pub use network::{
    DockerNetworkDetails, DockerNetworkId, DockerNetworkRow, Endpoint as DockerNetworkEndpoint,
};
pub use processes::{ContainerProcess, ContainerProcesses};
pub use restart::{ContainerRestartChange, ContainerRestartPolicy};
pub use usage::{CONTAINER_USAGE_LIMIT, ContainerUsage, ContainerUsageSnapshot};
pub use volume::{DockerVolumeDetails, DockerVolumeName, DockerVolumeRow, DockerVolumeTarget};
pub use volume_disk_usage::DockerVolumeDiskUsage;

const DEADLINE: Duration = Duration::from_secs(7);
const MAX_CONTAINERS: usize = 4096;
pub const CONTAINER_LOG_LINES: usize = 200;

const LIST_FORMAT: &str = include_str!("docker/list.gotmpl");

fn inspect_command(id: &ContainerId, format: &str) -> String {
    inspect_members_command(std::slice::from_ref(id), format)
}

fn inspect_members_command(ids: &[ContainerId], format: &str) -> String {
    let format: String = format.lines().map(str::trim).collect();
    let ids = ids
        .iter()
        .map(ContainerId::full)
        .collect::<Vec<_>>()
        .join(" ");
    format!(
        "LC_ALL=C docker container inspect --format {} -- {ids}",
        triage::quote(&format),
    )
}

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub struct ContainerId(String);

impl ContainerId {
    /// Validate a full Docker container ID before using it in a Docker command.
    pub fn parse(value: String) -> Result<Self> {
        ensure!(
            value.len() == 64
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()),
            "Docker did not report a full container ID"
        );
        Ok(Self(value))
    }

    pub fn full(&self) -> &str {
        &self.0
    }

    /// Each command verifies the ID in its own response. Docker may resolve
    /// a missing ID as a name, even when given all 64 characters.
    pub fn scratchpad_checks(&self) -> [String; 2] {
        [
            include_str!("docker/scratchpad_state.sh"),
            include_str!("docker/scratchpad_usage.sh"),
        ]
        .map(|script| {
            format!(
                "/bin/sh -c {} w11term-docker-check {}",
                triage::quote(script.trim_end()),
                self.full()
            )
        })
    }

    pub fn shell_command(&self) -> String {
        let script = include_str!("docker/container_shell.sh");
        format!(
            "/bin/sh -c {} w11term-docker-container-shell {}",
            triage::quote(script),
            self.full()
        )
    }

    fn change_command(&self, action: ControlAction) -> String {
        // Docker can fall back to a name match when an ID no longer exists.
        let id = self.full();
        let verb = action.verb();
        format!(
            "actual=$(LC_ALL=C docker container inspect --format '{{{{.Id}}}}' -- {id}) || exit $?\n\
             if [ \"$actual\" != '{id}' ]; then\n\
             printf '%s\\n' 'Docker no longer reports the reviewed container ID' >&2\n\
             exit 1\n\
             fi\n\
             exec env LC_ALL=C docker container {verb} -- {id}"
        )
    }

    fn logs_command(&self, follow: bool) -> String {
        self.logs_with_tail(follow, CONTAINER_LOG_LINES)
    }

    pub(super) fn new_entries_command(&self) -> String {
        self.logs_with_tail(true, 0)
    }

    fn logs_with_tail(&self, follow: bool, lines: usize) -> String {
        let (exec, follow) = if follow {
            ("exec env ", " --follow")
        } else {
            ("", "")
        };
        format!(
            "{exec}LC_ALL=C docker container logs --timestamps --tail={lines}{follow} -- {}",
            self.full()
        )
    }
}

#[derive(Debug)]
pub struct Container {
    pub id: ContainerId,
    pub name: String,
    pub image: String,
    pub state: String,
    pub status: String,
    pub ports: String,
    pub compose: Option<ComposeMembership>,
}

impl Container {
    pub fn needs_attention(&self) -> bool {
        matches!(self.state.as_str(), "dead" | "restarting") || self.status.contains("(unhealthy)")
    }

    pub fn inventory_labels(&self) -> (String, String) {
        let mut description = self.image.clone();
        if !self.ports.is_empty() {
            description.push_str(" · ");
            description.push_str(&self.ports);
        }
        if let Some(compose) = &self.compose {
            if let Some(service) = &compose.service {
                description.push_str(" · Compose service ");
                description.push_str(service);
            }
            if compose.one_off {
                description.push_str(" · One-off");
            }
        }
        (format!("{} · {}", self.state, self.status), description)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct ComposeMembership {
    pub project: String,
    pub service: Option<String>,
    pub one_off: bool,
}

impl ComposeMembership {
    fn from_labels(project: String, service: String, one_off: &str) -> Option<Self> {
        valid_compose_project(&project).then_some(Self {
            project,
            service: (!service.is_empty()).then_some(service),
            one_off: one_off.eq_ignore_ascii_case("true"),
        })
    }
}

fn valid_compose_project(project: &str) -> bool {
    let mut bytes = project.bytes();
    let alnum = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit();
    bytes.next().is_some_and(alnum) && bytes.all(|byte| alnum(byte) || matches!(byte, b'-' | b'_'))
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Record {
    #[serde(rename = "ID")]
    id: String,
    names: String,
    image: String,
    state: String,
    status: String,
    #[serde(default)]
    ports: String,
    #[serde(default)]
    compose_project: String,
    #[serde(default)]
    compose_service: String,
    #[serde(default)]
    compose_one_off: String,
}

fn inventory_hint(status: Option<u32>, diagnostic: &str) -> Option<&'static str> {
    match status {
        Some(127) => Some(
            "Docker CLI unavailable. Check that docker is on the remote SSH command PATH, then refresh.",
        ),
        Some(126) => Some(
            "Docker access denied. Check that this SSH account can run the Docker CLI, then refresh.",
        ),
        Some(1) => {
            let message = diagnostic.to_ascii_lowercase();
            if message.contains("permission denied") || message.contains("access denied") {
                Some(
                    "Docker access denied. Check this SSH account’s access to Docker, then refresh.",
                )
            } else if message.contains("cannot connect to the docker daemon")
                || message.contains("connection refused")
                || message.contains("is the docker daemon running")
            {
                Some(
                    "Docker daemon unreachable. Check the remote daemon and Docker context, then refresh.",
                )
            } else {
                None
            }
        }
        _ => None,
    }
}

impl Target {
    pub fn containers_blocking(self, mut cancel: oneshot::Receiver<()>) -> Result<Vec<Container>> {
        super::super::NETWORK.block_on(async {
            tokio::select! {
                biased;
                _ = &mut cancel => anyhow::bail!("SSH Docker container list was canceled"),
                result = self.containers() => result,
            }
        })
    }

    async fn containers(&self) -> Result<Vec<Container>> {
        let format: String = LIST_FORMAT.lines().map(str::trim).collect();
        let command = format!(
            "LC_ALL=C docker container ls --all --no-trunc --format {}",
            triage::quote(&format)
        );
        let bytes = self
            .read_on_connection(
                "SSH Docker container list",
                command,
                DEADLINE,
                768 * 1024,
                false,
            )
            .await
            .map_err(|error| {
                if let Some(exit) = error.downcast_ref::<triage::RemoteDiagnosticExit>()
                    && let Some(hint) = inventory_hint(exit.status, &exit.diagnostic)
                {
                    return error.context(hint);
                }
                error
            })?;
        parse(&bytes)
    }

    pub fn container_logs_blocking(
        self,
        id: ContainerId,
        cancel: oneshot::Receiver<()>,
    ) -> Result<String> {
        Ok(self.container_log_snapshot_blocking(id, cancel)?.text)
    }

    pub fn container_log_snapshot_blocking(
        self,
        id: ContainerId,
        mut cancel: oneshot::Receiver<()>,
    ) -> Result<RecentLogSnapshot> {
        let operation = "SSH Docker container logs";
        let command = id.logs_command(false);
        crate::ssh::NETWORK.block_on(async move {
            let mut output = snapshot_tail::Tail::new(snapshot_tail::RETAINED_BYTES, None, false);
            let read = self.read_on_connection_into(
                operation,
                command,
                DEADLINE,
                snapshot_tail::WIRE_BYTES,
                true,
                &mut output,
            );
            tokio::select! {
                biased;
                _ = &mut cancel => bail!("{operation} was canceled"),
                result = read => result?,
            }
            Ok(output.finish_docker().0)
        })
    }

    pub fn container_log_range_blocking(
        self,
        id: ContainerId,
        range: LogRange,
        cancel: &mut oneshot::Receiver<()>,
    ) -> Result<std::fs::File> {
        self.read_log_range(
            "SSH Docker log history",
            format!(
                "LC_ALL=C docker container logs --timestamps {} -- {}",
                range.docker_options(),
                id.full(),
            ),
            cancel,
            true,
        )
    }

    pub fn change_container_blocking(
        self,
        id: ContainerId,
        action: ControlAction,
    ) -> ChangeOutcome {
        self.change_blocking(id.change_command(action))
    }

    pub fn follow_container_logs(self, id: ContainerId) -> LogFollow {
        self.follow_log("SSH Docker container logs", id.logs_command(true), true)
    }
}

fn parse(bytes: &[u8]) -> Result<Vec<Container>> {
    let output = std::str::from_utf8(bytes).context("Docker inventory is not UTF-8")?;
    let mut seen = HashSet::new();
    let mut rows = Vec::new();
    for line in output.lines().filter(|line| !line.trim().is_empty()) {
        ensure!(rows.len() < MAX_CONTAINERS, "Too many Docker containers");
        let wire: Record = serde_json::from_str(line).context("Invalid Docker container record")?;
        let id = ContainerId::parse(wire.id)?;
        ensure!(seen.insert(id.clone()), "Duplicate Docker container ID");
        let name = if wire.names.is_empty() {
            id.full()[..12].into()
        } else {
            wire.names
        };
        rows.push(Container {
            id,
            name,
            image: wire.image,
            state: wire.state,
            status: wire.status,
            ports: wire.ports,
            compose: ComposeMembership::from_labels(
                wire.compose_project,
                wire.compose_service,
                &wire.compose_one_off,
            ),
        });
    }
    rows.sort_by(|left, right| {
        (!left.needs_attention())
            .cmp(&!right.needs_attention())
            .then_with(|| left.name.cmp(&right.name))
            .then_with(|| left.id.full().cmp(right.id.full()))
    });
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inventory_guidance_requires_a_known_exit_and_keeps_unknown_failures_distinct() {
        let denied = "permission denied while trying to connect to the Docker daemon socket";
        let down = "Cannot connect to the Docker daemon at unix:///var/run/docker.sock";
        for (status, message, prefix) in [
            (127, "", "Docker CLI unavailable"),
            (126, "", "Docker access denied"),
            (1, denied, "Docker access denied"),
            (1, down, "Docker daemon unreachable"),
            (
                1,
                "dial tcp: connection refused",
                "Docker daemon unreachable",
            ),
        ] {
            assert!(
                inventory_hint(Some(status), message)
                    .unwrap()
                    .starts_with(prefix)
            );
        }
        assert!(inventory_hint(Some(1), "unknown flag").is_none());
        assert!(inventory_hint(None, denied).is_none());
        assert!(inventory_hint(Some(0), down).is_none());
        assert!(parse(b"").unwrap().is_empty());
    }

    #[test]
    fn scratchpad_checks_project_only_the_selected_containers_state_and_usage() {
        let id = ContainerId::parse("ab".repeat(32)).unwrap();
        let [state, usage] = id.scratchpad_checks();
        for command in [&state, &usage] {
            crate::ssh::ReviewedCheck::validate(command).unwrap();
            assert!(command.ends_with(&format!(" w11term-docker-check {}", id.full())));
            assert!(command.contains("exit 82"));
            for forbidden in [
                ".Config",
                ".Args",
                ".Name",
                ".Error",
                ".Log",
                "json .",
                "docker exec",
            ] {
                assert!(!command.contains(forbidden));
            }
        }
        assert!(state.contains("{{.Id}} State: {{.State.Status}}"));
        assert!(usage.contains("stats --no-stream --no-trunc"));
        assert!(usage.contains("{{.ID}} CPU: {{.CPUPerc}}"));
    }

    #[test]
    fn parses_all_states_and_targets_the_exact_container_id() -> Result<()> {
        let active = "a".repeat(64);
        let restart = "b".repeat(64);
        let output = [
            serde_json::json!({"ID":active,"Names":"alpha","Image":"alpine","State":"exited","Status":"Exited (0)","Ports":""}),
            serde_json::json!({"ID":restart,"Names":"beta","Image":"nginx","State":"restarting","Status":"Restarting (1)","Ports":"80/tcp","ComposeProject":"edge-prod","ComposeService":"gateway"}),
        ].map(|value| value.to_string()).join("\n");
        let rows = parse(output.as_bytes())?;
        assert_eq!(
            rows.iter().map(|row| row.name.as_str()).collect::<Vec<_>>(),
            ["beta", "alpha"]
        );
        assert!(
            rows[0]
                .id
                .logs_command(false)
                .ends_with(&format!("--tail=200 -- {restart}"))
        );
        assert_eq!(
            rows[0].id.logs_command(true),
            format!(
                "exec env LC_ALL=C docker container logs --timestamps --tail=200 --follow -- {restart}"
            )
        );
        for (action, verb) in ControlAction::ALL
            .into_iter()
            .zip(["start", "stop", "restart"])
        {
            let command = rows[0].id.change_command(action);
            assert!(command.starts_with(&format!(
                "actual=$(LC_ALL=C docker container inspect --format '{{{{.Id}}}}' -- {restart}) || exit $?\n"
            )));
            assert!(command.contains(&format!("if [ \"$actual\" != '{restart}' ]; then")));
            assert!(command.ends_with(&format!(
                "exec env LC_ALL=C docker container {verb} -- {restart}"
            )));
        }
        assert_eq!(rows[1].state, "exited");
        assert_eq!(
            rows[0].compose,
            Some(ComposeMembership {
                project: "edge-prod".into(),
                service: Some("gateway".into()),
                one_off: false,
            })
        );
        assert!(rows[1].compose.is_none());
        assert!(ComposeMembership::from_labels("-invalid".into(), "web".into(), "").is_none());
        assert_eq!(
            ComposeMembership::from_labels("a_project".into(), String::new(), "True"),
            Some(ComposeMembership {
                project: "a_project".into(),
                service: None,
                one_off: true,
            })
        );
        assert!(ContainerId::parse("a".repeat(12)).is_err());
        assert!(ContainerId::parse("a; ls".repeat(16)).is_err());
        assert!(parse(format!("{output}\n{output}").as_bytes()).is_err());
        Ok(())
    }
}
