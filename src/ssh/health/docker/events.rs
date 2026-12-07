use super::{
    ContainerId, DEADLINE, DockerImageId, DockerNetworkId, DockerVolumeName, LogFollow, Target,
    triage,
};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use std::collections::VecDeque;
use tokio::sync::oneshot;

const FORMAT: &str = include_str!("events.gotmpl");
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

#[derive(Debug)]
pub struct DockerEvent {
    pub id: String,
    pub kind: String,
    pub name: Option<String>,
    pub scope: Option<String>,
    pub event: ContainerEvent,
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
        let record: Record = serde_json::from_str(line).context("Invalid Docker event")?;
        Ok(record.into())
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
    #[serde(flatten)]
    event: EventRecord,
}

#[derive(Deserialize)]
struct EventRecord {
    action: String,
    time_nano: i64,
    time: i64,
    exit_code: Option<String>,
    signal: Option<String>,
}

impl From<EventRecord> for ContainerEvent {
    fn from(record: EventRecord) -> Self {
        let time = if record.time_nano > 0 {
            Some(DateTime::from_timestamp_nanos(record.time_nano))
        } else if record.time > 0 {
            DateTime::from_timestamp(record.time, 0)
        } else {
            None
        };
        Self {
            time,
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
        let bytes = self.read_blocking(
            "SSH Docker container events",
            command(Some(&id), window, false),
            DEADLINE,
            MAX_OUTPUT,
            cancel,
        )?;
        parse(&id, &bytes)
    }

    pub fn docker_activity_blocking(
        self,
        window: ContainerEventsWindow,
        cancel: oneshot::Receiver<()>,
    ) -> Result<Vec<DockerEvent>> {
        let bytes = self.read_blocking(
            "SSH Docker activity",
            command(None, window, false),
            DEADLINE,
            MAX_OUTPUT,
            cancel,
        )?;
        parse_activity(&bytes)
    }

    pub fn follow_docker_activity(self, window: ContainerEventsWindow) -> LogFollow {
        self.follow_json_lines("SSH Docker activity", command(None, window, true))
    }
}

fn command(id: Option<&ContainerId>, window: ContainerEventsWindow, follow: bool) -> String {
    let format: String = FORMAT.lines().map(str::trim).collect();
    let filters = id.map_or_else(String::new, |id| {
        format!(" --filter=type=container --filter=container={}", id.full())
    });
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
        triage::quote(&format)
    )
}

fn parse(id: &ContainerId, bytes: &[u8]) -> Result<Vec<ContainerEvent>> {
    Ok(parse_records(bytes, |record| {
        ensure!(
            record.id == id.full() && record.kind == "container",
            "Docker returned an event for a different container"
        );
        Ok(())
    })?
    .map(|record| record.event.into())
    .collect())
}

fn parse_activity(bytes: &[u8]) -> Result<Vec<DockerEvent>> {
    Ok(parse_records(bytes, |_| Ok(()))?
        .map(DockerEvent::from)
        .collect())
}

fn parse_records(
    bytes: &[u8],
    check: impl Fn(&Record) -> Result<()>,
) -> Result<impl Iterator<Item = Record>> {
    let output = std::str::from_utf8(bytes).context("Docker events are not UTF-8")?;
    let mut events = VecDeque::new();
    for line in output.lines().filter(|line| !line.trim().is_empty()) {
        let record: Record = serde_json::from_str(line).context("Invalid Docker event")?;
        check(&record)?;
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
            let command = command(Some(&id), window, false);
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
    fn daemon_activity_preserves_object_scope_and_links_resources_by_identity() -> Result<()> {
        let command = command(None, ContainerEventsWindow::Hour, false);
        assert!(command.starts_with("LC_ALL=C docker events --since=1h --until=-1s --format "));
        assert!(!command.contains("--filter"));
        assert!(!command.contains("{{json .Actor.Attributes}}"));
        let live = super::command(None, ContainerEventsWindow::Day, true);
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
        let events = parse(&id, format!("{first}\n\n{second}\n").as_bytes())?;
        assert_eq!(events[0].time.unwrap().timestamp(), 1782864300);
        assert_eq!(events[0].signal.as_deref(), Some("15"));
        assert_eq!(events[1].time.unwrap().timestamp_subsec_nanos(), 1_020_300);
        assert_eq!(events[1].exit_code, Some(137));
        assert_eq!(events[1].action, "die");
        assert!(parse(&id, b"").unwrap().is_empty());
        assert_eq!(
            parse(&id, format!("{first}\n").repeat(MAX_EVENTS + 1).as_bytes())?.len(),
            MAX_EVENTS
        );
        record["id"] = json!("b".repeat(64));
        assert!(parse(&id, format!("{first}\n{record}\n").as_bytes()).is_err());
        record["id"] = json!(id.full());
        record["kind"] = json!("network");
        assert!(parse(&id, record.to_string().as_bytes()).is_err());
        Ok(())
    }
}
