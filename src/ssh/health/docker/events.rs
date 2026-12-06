use super::{ContainerId, DEADLINE, Target, triage};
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

#[derive(Deserialize)]
struct Record {
    id: String,
    kind: String,
    action: String,
    time_nano: i64,
    time: i64,
    exit_code: Option<String>,
    signal: Option<String>,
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
            command(&id, window),
            DEADLINE,
            MAX_OUTPUT,
            cancel,
        )?;
        parse(&id, &bytes)
    }
}

fn command(id: &ContainerId, window: ContainerEventsWindow) -> String {
    let format: String = FORMAT.lines().map(str::trim).collect();
    // Docker rounds relative bounds to seconds. End at the next second boundary
    // so an event recorded in the current second can appear in this snapshot.
    format!(
        "LC_ALL=C docker events --since={} --until=-1s --filter=type=container --filter=container={} --format {}",
        window.duration(),
        id.full(),
        triage::quote(&format)
    )
}

fn parse(id: &ContainerId, bytes: &[u8]) -> Result<Vec<ContainerEvent>> {
    let output = std::str::from_utf8(bytes).context("Docker container events are not UTF-8")?;
    let mut events = VecDeque::new();
    for line in output.lines().filter(|line| !line.trim().is_empty()) {
        let record: Record =
            serde_json::from_str(line).context("Invalid Docker container event")?;
        ensure!(
            record.id == id.full() && record.kind == "container",
            "Docker returned an event for a different container"
        );
        let time = if record.time_nano > 0 {
            Some(DateTime::from_timestamp_nanos(record.time_nano))
        } else if record.time > 0 {
            DateTime::from_timestamp(record.time, 0)
        } else {
            None
        };
        if events.len() == MAX_EVENTS {
            events.pop_front();
        }
        events.push_back(ContainerEvent {
            time,
            action: record.action,
            exit_code: record.exit_code.and_then(|code| code.parse().ok()),
            signal: record.signal.filter(|signal| !signal.is_empty()),
        });
    }
    Ok(events.into_iter().rev().collect())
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
            let command = command(&id, window);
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
