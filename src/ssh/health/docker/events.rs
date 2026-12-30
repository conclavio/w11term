use super::{
    ContainerId, DEADLINE, DockerImageId, DockerNetworkId, DockerVolumeName, LogFollow, LogRange,
    Target, triage, valid_compose_project,
};
use crate::diagnostic_text::safe_text;
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use std::collections::VecDeque;
use tokio::sync::oneshot;

const FORMAT: &str = include_str!("events.gotmpl");
const RANGE_PROBE: &str = include_str!("events_range.sh");
const MAX_OUTPUT: usize = 128 * 1024;
const MAX_EVENTS: usize = 256;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ContainerEventsWindow {
    QuarterHour,
    #[default]
    Hour,
    Day,
}

impl ContainerEventsWindow {
    pub const OPTIONS: [Self; 3] = [Self::QuarterHour, Self::Hour, Self::Day];

    pub fn label(self) -> &'static str {
        match self {
            Self::QuarterHour => "Last 15 minutes",
            Self::Hour => "Last hour",
            Self::Day => "Last 24 hours",
        }
    }

    fn duration(self) -> &'static str {
        match self {
            Self::QuarterHour => "15m",
            Self::Hour => "1h",
            Self::Day => "24h",
        }
    }
}

#[derive(Debug)]
pub struct ContainerEvent {
    pub time: Option<DateTime<Utc>>,
    pub action: String,
    pub exit_code: Option<i64>,
    pub signal: Option<String>,
}

impl ContainerEvent {
    pub fn description(&self) -> String {
        let mut description = safe_text(&self.action);
        if let Some(code) = self.exit_code {
            description.push_str(&format!(" · Exit {code}"));
        }
        if let Some(signal) = &self.signal {
            description.push_str(&format!(" · Signal {}", safe_text(signal)));
        }
        description
    }
}

#[derive(Debug)]
pub struct DockerEvent {
    pub id: String,
    pub kind: String,
    pub name: Option<String>,
    pub scope: Option<String>,
    pub compose_project: Option<String>,
    pub compose_service: Option<String>,
    pub event: ContainerEvent,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComposeActivityScope {
    project: String,
    service: Option<String>,
}

impl ComposeActivityScope {
    pub fn new(project: &str, service: Option<&str>) -> Option<Self> {
        if service.is_some_and(|name| name.is_empty() || name.chars().any(char::is_control)) {
            return None;
        }
        valid_compose_project(project).then(|| Self {
            project: project.into(),
            service: service.map(str::to_owned),
        })
    }

    pub fn project(&self) -> &str {
        &self.project
    }

    pub fn service(&self) -> Option<&str> {
        self.service.as_deref()
    }

    fn includes(&self, record: &Record) -> bool {
        record.kind == "container"
            && record.compose_project.as_deref() == Some(self.project())
            && self
                .service()
                .is_none_or(|service| record.compose_service.as_deref() == Some(service))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DockerEventResource {
    Container(ContainerId),
    Network(DockerNetworkId),
    Image(DockerImageId),
    CurrentVolume(DockerVolumeName),
}

impl DockerEvent {
    pub fn from_activity_line(line: &str) -> Result<Self> {
        Ok(Record::from_line(line)?.into())
    }

    pub fn from_scoped_activity_line(
        line: &str,
        scope: Option<&ComposeActivityScope>,
    ) -> Result<Option<Self>> {
        let record = Record::from_line(line)?;
        Ok(scope
            .is_none_or(|scope| scope.includes(&record))
            .then(|| record.into()))
    }

    pub fn container_id(&self) -> Option<ContainerId> {
        if self.kind == "container" && self.event.action != "destroy" {
            ContainerId::parse(self.id.clone()).ok()
        } else {
            None
        }
    }

    pub fn resource(&self) -> Option<DockerEventResource> {
        use DockerEventResource::*;
        match self.kind.as_str() {
            "container" => self.container_id().map(Container),
            "network" if !matches!(self.event.action.as_str(), "destroy" | "remove") => {
                // The event actor carries an opaque network ID. The inspector
                // requires the daemon to return that exact ID before displaying it.
                DockerNetworkId::parse(&self.id).map(Network)
            }
            "image" if self.event.action != "delete" => DockerImageId::parse(&self.id).map(Image),
            "volume" => DockerVolumeName::parse(&self.id).map(CurrentVolume),
            _ => None,
        }
    }
}

impl From<Record> for DockerEvent {
    fn from(record: Record) -> Self {
        Self {
            id: record.id,
            kind: record.kind,
            name: record.name.filter(|name| !name.is_empty()),
            scope: record.scope.filter(|scope| !scope.is_empty()),
            compose_project: record.compose_project.filter(|project| !project.is_empty()),
            compose_service: record.compose_service.filter(|service| !service.is_empty()),
            event: record.event.into(),
        }
    }
}

#[derive(Deserialize)]
struct Record {
    id: String,
    kind: String,
    name: Option<String>,
    scope: Option<String>,
    compose_project: Option<String>,
    compose_service: Option<String>,
    #[serde(flatten)]
    event: EventRecord,
}

impl Record {
    fn from_line(line: &str) -> Result<Self> {
        serde_json::from_str(line).context("Invalid Docker event")
    }
}

#[derive(Deserialize)]
struct EventRecord {
    action: String,
    time_nano: i64,
    time: i64,
    exit_code: Option<String>,
    signal: Option<String>,
}

impl EventRecord {
    fn timestamp(&self) -> Option<DateTime<Utc>> {
        if self.time_nano > 0 {
            Some(DateTime::from_timestamp_nanos(self.time_nano))
        } else if self.time > 0 {
            DateTime::from_timestamp(self.time, 0)
        } else {
            None
        }
    }
}

impl From<EventRecord> for ContainerEvent {
    fn from(record: EventRecord) -> Self {
        Self {
            time: record.timestamp(),
            action: record.action,
            exit_code: record.exit_code.and_then(|code| code.parse().ok()),
            signal: record.signal.filter(|signal| !signal.is_empty()),
        }
    }
}

impl Target {
    pub fn container_events_blocking(
        self,
        id: ContainerId,
        window: ContainerEventsWindow,
        cancel: oneshot::Receiver<()>,
    ) -> Result<Vec<ContainerEvent>> {
        let bytes = self
            .read_blocking(
                "SSH Docker container events",
                command(Filter::Container(&id), window, false),
                DEADLINE,
                MAX_OUTPUT,
                cancel,
            )
            .map_err(super::explain_availability)?;
        parse(&id, &bytes, None)
    }

    pub fn container_event_range_blocking(
        self,
        id: ContainerId,
        range: LogRange,
        cancel: oneshot::Receiver<()>,
    ) -> Result<Vec<ContainerEvent>> {
        let bytes = self.read_blocking(
            "SSH Docker container event history",
            range_command(&id, range),
            DEADLINE,
            MAX_OUTPUT,
            cancel,
        )?;
        parse(&id, &bytes, Some(range))
    }

    pub fn docker_activity_blocking(
        self,
        window: ContainerEventsWindow,
        cancel: oneshot::Receiver<()>,
    ) -> Result<Vec<DockerEvent>> {
        self.activity_blocking(window, None, cancel)
    }

    pub fn activity_blocking(
        self,
        window: ContainerEventsWindow,
        scope: Option<&ComposeActivityScope>,
        cancel: oneshot::Receiver<()>,
    ) -> Result<Vec<DockerEvent>> {
        let bytes = self
            .read_blocking(
                "SSH Docker activity",
                command(scope.map_or(Filter::Daemon, Filter::Compose), window, false),
                DEADLINE,
                MAX_OUTPUT,
                cancel,
            )
            .map_err(super::explain_availability)?;
        parse_activity(&bytes, scope)
    }

    pub fn follow_docker_activity(self, window: ContainerEventsWindow) -> LogFollow {
        self.follow_activity(window, None)
    }

    pub fn follow_activity(
        self,
        window: ContainerEventsWindow,
        scope: Option<&ComposeActivityScope>,
    ) -> LogFollow {
        self.follow_docker_events(
            "SSH Docker activity",
            command(scope.map_or(Filter::Daemon, Filter::Compose), window, true),
        )
    }
}

enum Filter<'a> {
    Daemon,
    Container(&'a ContainerId),
    Compose(&'a ComposeActivityScope),
}

fn quoted_projection() -> String {
    let format: String = FORMAT.lines().map(str::trim).collect();
    triage::quote(&format)
}

// Unlike the sidebar's follow, a script waiting for the next event must
// never replay a retained time window. Filter the projection locally.
pub(crate) fn new_events_command() -> String {
    format!(
        "exec env LC_ALL=C docker events --format {}",
        quoted_projection()
    )
}

fn command(filter: Filter<'_>, window: ContainerEventsWindow, follow: bool) -> String {
    let filters = match filter {
        Filter::Daemon => String::new(),
        Filter::Container(id) => {
            format!(" --filter=type=container --filter=container={}", id.full())
        }
        Filter::Compose(scope) => {
            let project = triage::quote(&format!(
                "label=com.docker.compose.project={}",
                scope.project()
            ));
            let mut filters = format!(" --filter=type=container --filter {project}");
            if let Some(service) = scope.service() {
                let service = triage::quote(&format!("label=com.docker.compose.service={service}"));
                filters.push_str(&format!(" --filter {service}"));
            }
            filters
        }
    };
    // Docker rounds relative bounds to seconds. End at the next second boundary
    // so an event recorded in the current second can appear in this snapshot.
    let (prefix, until) = if follow {
        ("exec env ", "")
    } else {
        ("", " --until=-1s")
    };
    format!(
        "{prefix}LC_ALL=C docker events --since={}{until}{filters} --format {}",
        window.duration(),
        quoted_projection()
    )
}

fn range_command(id: &ContainerId, range: LogRange) -> String {
    let (from, before) = range.bounds();
    format!(
        "/bin/sh -c {} w11term-docker-event-range {} {} {} {}",
        triage::quote(RANGE_PROBE),
        from.timestamp(),
        before.timestamp() - 1,
        id.full(),
        quoted_projection()
    )
}

fn parse(id: &ContainerId, bytes: &[u8], range: Option<LogRange>) -> Result<Vec<ContainerEvent>> {
    let bounds = range.map(LogRange::bounds);
    Ok(parse_records(bytes, |record| {
        ensure!(
            record.id == id.full() && record.kind == "container",
            "Docker returned an event for a different container"
        );
        Ok(bounds.is_none_or(|(from, before)| {
            record
                .event
                .timestamp()
                .is_some_and(|time| from <= time && time < before)
        }))
    })?
    .map(|record| record.event.into())
    .collect())
}

fn parse_activity(bytes: &[u8], scope: Option<&ComposeActivityScope>) -> Result<Vec<DockerEvent>> {
    Ok(parse_records(bytes, |record| {
        Ok(scope.is_none_or(|scope| scope.includes(record)))
    })?
    .map(DockerEvent::from)
    .collect())
}

fn parse_records(
    bytes: &[u8],
    check: impl Fn(&Record) -> Result<bool>,
) -> Result<impl Iterator<Item = Record>> {
    let output = std::str::from_utf8(bytes).context("Docker events are not UTF-8")?;
    let mut events = VecDeque::new();
    for line in output.lines().filter(|line| !line.trim().is_empty()) {
        let record = Record::from_line(line)?;
        if !check(&record)? {
            continue;
        }
        if events.len() == MAX_EVENTS {
            events.pop_front();
        }
        events.push_back(record);
    }
    Ok(events.into_iter().rev())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn event_queries_bound_time_and_use_one_full_id_with_a_narrow_projection() -> Result<()> {
        let id = ContainerId::parse("a".repeat(64))?;
        for (window, duration) in ContainerEventsWindow::OPTIONS
            .into_iter()
            .zip(["15m", "1h", "24h"])
        {
            let command = command(Filter::Container(&id), window, false);
            assert!(command.starts_with(&format!(
                "LC_ALL=C docker events --since={duration} --until=-1s --filter=type=container --filter=container={} --format ",
                id.full(),
            )));
            assert!(command.contains(r#"index .Actor.Attributes "exitCode""#));
            assert!(!command.contains("{{json .Actor}}"));
        }
        Ok(())
    }

    #[test]
    fn historical_command_carries_whole_seconds_and_exact_id_to_the_snapshot_probe() -> Result<()> {
        let id = ContainerId::parse("a".repeat(64))?;
        let range = LogRange::new(
            DateTime::from_timestamp(1_782_864_150, 0).unwrap(),
            DateTime::from_timestamp(1_782_864_450, 0).unwrap(),
        )?;
        let command = range_command(&id, range);
        assert!(command.starts_with(&format!("/bin/sh -c {} ", triage::quote(RANGE_PROBE))));
        assert!(command.ends_with(&format!(
            "w11term-docker-event-range 1782864150 1782864449 {} {}",
            id.full(),
            quoted_projection()
        )));
        assert!(command.contains(r#"index .Actor.Attributes "exitCode""#));
        assert!(!command.contains("{{json .Actor}}"));
        Ok(())
    }

    #[test]
    fn daemon_activity_preserves_object_scope_and_links_resources_by_identity() -> Result<()> {
        let command = command(Filter::Daemon, ContainerEventsWindow::Hour, false);
        assert!(command.starts_with("LC_ALL=C docker events --since=1h --until=-1s --format "));
        assert!(!command.contains("--filter"));
        assert!(!command.contains("{{json .Actor.Attributes}}"));
        let live = super::command(Filter::Daemon, ContainerEventsWindow::Day, true);
        assert!(live.starts_with("exec env LC_ALL=C docker events --since=24h --format "));
        assert!(!live.contains("--until") && !live.contains("--filter"));
        let id = "a".repeat(64);
        let record = |kind, actor: &str, name: Option<&str>, action| {
            json!({"id": actor, "name": name, "kind": kind, "action": action,
                   "scope":"local", "time_nano":0, "time": 1782864300})
        };
        let stopped = record("container", &id, Some("work"), "die");
        let destroyed = record("container", &id, Some("work"), "destroy");
        let network = record("network", &id, Some("internal-net"), "connect");
        let volume = record("volume", "data", None, "unmount");
        let short = record("container", &id[..12], None, "start");
        let events = parse_activity(
            format!("{stopped}\n{destroyed}\n{network}\n{volume}\n{short}").as_bytes(),
            None,
        )?;
        assert!(
            events[..4]
                .iter()
                .all(|event| event.container_id().is_none())
        );
        assert_eq!(events[1].id, "data");
        assert_eq!(events[2].name.as_deref(), Some("internal-net"));
        assert_eq!(events[2].scope.as_deref(), Some("local"));
        assert_eq!(events[4].container_id().unwrap().full(), id);
        assert!(
            matches!(events[1].resource(), Some(DockerEventResource::CurrentVolume(name)) if name.as_str() == "data")
        );
        assert!(
            matches!(events[2].resource(), Some(DockerEventResource::Network(network)) if network.full() == id)
        );
        assert!(events[3].resource().is_none());
        let image_id = format!("sha256:{id}");
        let image = record("image", &image_id, Some("repo:tag"), "tag");
        assert!(matches!(
            DockerEvent::from_activity_line(&image.to_string())?.resource(),
            Some(DockerEventResource::Image(image)) if image.as_str() == image_id
        ));
        for row in [
            record("image", &image_id, None, "delete"),
            record("image", "repo:tag", None, "pull"),
            record("network", &id, None, "remove"),
            record("network", "--help", None, "connect"),
            record("volume", "../other", None, "mount"),
        ] {
            assert!(
                DockerEvent::from_activity_line(&row.to_string())?
                    .resource()
                    .is_none()
            );
        }
        Ok(())
    }

    #[test]
    fn compose_activity_checks_exact_labels_for_history_and_follow() -> Result<()> {
        let project = ComposeActivityScope::new("edge-prod", None).unwrap();
        let worker = ComposeActivityScope::new("edge-prod", Some("worker")).unwrap();
        assert!(ComposeActivityScope::new("../edge-prod", None).is_none());
        for service in ["", "worker\nextra", "worker\0extra"] {
            assert!(ComposeActivityScope::new("edge-prod", Some(service)).is_none());
        }
        let record = |id, kind, project, service, action| {
            json!({
                "id": id, "kind": kind, "compose_project": project, "compose_service": service,
                "action": action, "time": 1782864300, "time_nano": 0,
            })
            .to_string()
        };
        let rows = [
            record("a", "container", Some("edge-prod"), "gateway", "start"),
            record("b", "container", Some("edge-prod"), "worker", "destroy"),
            record(
                "c",
                "container",
                Some("edge-prod-staging"),
                "worker",
                "start",
            ),
            record("d", "volume", Some("edge-prod"), "worker", "mount"),
            record("e", "container", None, "worker", "start"),
        ];
        let input = rows.join("\n");
        let ids = |scope| -> Result<Vec<String>> {
            Ok(parse_activity(input.as_bytes(), Some(scope))?
                .into_iter()
                .map(|event| event.id)
                .collect())
        };
        assert_eq!(ids(&project)?, ["b", "a"]);
        assert_eq!(ids(&worker)?, ["b"]);
        for (index, row) in rows.iter().enumerate() {
            assert_eq!(
                DockerEvent::from_scoped_activity_line(row, Some(&worker))?.is_some(),
                index == 1
            );
        }
        let snapshot = command(
            Filter::Compose(&project),
            ContainerEventsWindow::Hour,
            false,
        );
        assert!(snapshot.starts_with(
            "LC_ALL=C docker events --since=1h --until=-1s --filter=type=container --filter 'label=com.docker.compose.project=edge-prod' --format "
        ));
        let live = command(Filter::Compose(&worker), ContainerEventsWindow::Day, true);
        assert!(live.starts_with(
            "exec env LC_ALL=C docker events --since=24h --filter=type=container --filter 'label=com.docker.compose.project=edge-prod' --filter 'label=com.docker.compose.service=worker' --format "
        ));
        let quoted = ComposeActivityScope::new("edge-prod", Some("worker's service")).unwrap();
        assert!(
            command(Filter::Compose(&quoted), ContainerEventsWindow::Hour, false).contains(
                &triage::quote("label=com.docker.compose.service=worker's service")
            )
        );
        Ok(())
    }

    #[test]
    fn keeps_recent_events_in_recorded_order_and_refuses_other_sources() -> Result<()> {
        let id = ContainerId::parse("a".repeat(64))?;
        let mut record = json!({
            "id": id.full(), "kind": "container", "action": "die", "time": 1782864300,
            "time_nano": 1782864300001020300i64, "exit_code": "137", "signal": "",
        });
        let first = record.to_string();
        record["time_nano"] = json!(0);
        record["action"] = json!("kill");
        record["exit_code"] = json!("");
        record["signal"] = json!("15");
        let second = record.to_string();
        let events = parse(&id, format!("{first}\n\n{second}\n").as_bytes(), None)?;
        assert_eq!(events[0].time.unwrap().timestamp(), 1782864300);
        assert_eq!(events[0].signal.as_deref(), Some("15"));
        assert_eq!(events[1].time.unwrap().timestamp_subsec_nanos(), 1_020_300);
        assert_eq!(events[1].exit_code, Some(137));
        assert_eq!(events[1].action, "die");
        assert!(parse(&id, b"", None)?.is_empty());
        assert_eq!(
            parse(
                &id,
                format!("{first}\n").repeat(MAX_EVENTS + 1).as_bytes(),
                None
            )?
            .len(),
            MAX_EVENTS
        );
        record["id"] = json!("b".repeat(64));
        assert!(parse(&id, format!("{first}\n{record}\n").as_bytes(), None).is_err());
        record["id"] = json!(id.full());
        record["kind"] = json!("network");
        assert!(parse(&id, record.to_string().as_bytes(), None).is_err());
        Ok(())
    }

    #[test]
    fn historical_events_keep_exact_bounds_and_destroyed_identity_before_retention() -> Result<()> {
        let id = ContainerId::parse("a".repeat(64))?;
        let from = DateTime::from_timestamp(1_782_864_300, 0).unwrap();
        let before = DateTime::from_timestamp(1_782_864_600, 0).unwrap();
        let range = LogRange::new(from, before)?;
        let start = from.timestamp_nanos_opt().unwrap();
        let end = before.timestamp_nanos_opt().unwrap();
        let record = |action, time_nano, time| {
            json!({
                "id": id.full(), "kind": "container", "action": action,
                "time_nano": time_nano, "time": time,
            })
        };
        let rows = [
            record("old", start - 1, from.timestamp()),
            record("start", start, from.timestamp()),
            record("die", 0, before.timestamp() - 1),
            record("destroy", end - 1, before.timestamp()),
            record("outside", end, before.timestamp()),
            record("untimed", 0, 0),
        ];
        let mut output = rows.map(|row| row.to_string()).join("\n");
        output.push_str(
            &format!("\n{}", record("outside", end, before.timestamp())).repeat(MAX_EVENTS + 1),
        );
        let events = parse(&id, output.as_bytes(), Some(range))?;
        assert_eq!(
            events
                .iter()
                .map(|event| event.action.as_str())
                .collect::<Vec<_>>(),
            ["destroy", "die", "start"]
        );
        let mut wrong_id = record("other", end, before.timestamp());
        wrong_id["id"] = json!("b".repeat(64));
        assert!(parse(&id, wrong_id.to_string().as_bytes(), Some(range)).is_err());
        Ok(())
    }
}
