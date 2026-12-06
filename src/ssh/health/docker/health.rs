use super::{ContainerId, DEADLINE, Target, inspect_command};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Deserializer};
use tokio::sync::oneshot;

const FORMAT: &str = include_str!("health.gotmpl");
const MAX_OUTPUT: usize = 192 * 1024;
const MAX_RUNS: usize = 16;

#[derive(Debug, Deserialize)]
pub struct ContainerHealthChecks {
    id: String,
    pub configured: bool,
    pub state: Option<ContainerHealthState>,
}

#[derive(Debug, Deserialize)]
pub struct ContainerHealthState {
    pub status: Option<String>,
    pub failing_streak: Option<u64>,
    pub runs: Vec<ContainerHealthCheck>,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
pub struct ContainerHealthCheck {
    #[serde(default, deserialize_with = "docker_time")]
    pub started: Option<DateTime<Utc>>,
    #[serde(default, deserialize_with = "docker_time")]
    pub finished: Option<DateTime<Utc>>,
    pub exit_code: Option<i64>,
    pub output: Option<String>,
}

fn docker_time<'de, D: Deserializer<'de>>(value: D) -> Result<Option<DateTime<Utc>>, D::Error> {
    Ok(Option::<String>::deserialize(value)?
        .and_then(|value| DateTime::parse_from_rfc3339(&value).ok())
        .filter(|time| time.timestamp() >= 0)
        .map(|time| time.to_utc()))
}

impl Target {
    pub fn container_health_checks_blocking(
        self,
        id: ContainerId,
        cancel: oneshot::Receiver<()>,
    ) -> Result<ContainerHealthChecks> {
        let bytes = self.read_blocking(
            "SSH Docker health checks",
            inspect_command(&id, FORMAT),
            DEADLINE,
            MAX_OUTPUT,
            cancel,
        )?;
        parse(&id, &bytes)
    }
}

fn parse(id: &ContainerId, bytes: &[u8]) -> Result<ContainerHealthChecks> {
    let mut checks: ContainerHealthChecks =
        serde_json::from_slice(bytes).context("Invalid Docker health check history")?;
    ensure!(
        checks.id == id.full(),
        "Docker no longer reports the selected container ID"
    );
    if let Some(state) = &mut checks.state {
        // Docker returns its retained runs in recording order.
        state.runs.reverse();
        state.runs.truncate(MAX_RUNS);
    }
    Ok(checks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn health_read_uses_one_exact_id_and_a_narrow_projection() -> Result<()> {
        let id = ContainerId::parse("a".repeat(64))?;
        let command = inspect_command(&id, FORMAT);
        assert!(command.ends_with(&format!(" -- {}", id.full())));
        assert!(command.contains(r#"index . "Log""#));
        assert!(command.contains(r#"index . "Output""#));
        for field in ["Env", "Labels", "json .Config", "json .State"] {
            assert!(!command.contains(field), "{field}");
        }
        Ok(())
    }

    #[test]
    fn checks_identity_and_keeps_the_latest_runs_with_precise_times_and_output() -> Result<()> {
        let id = ContainerId::parse("a".repeat(64))?;
        let checks = (0..MAX_RUNS + 2)
            .map(|index| {
                json!({
                    "started": "2026-11-01T08:30:00.001020300Z",
                    "finished": "2026-11-01T08:30:00.121020300Z",
                    "exit_code": index,
                    "output": "first line\nsecond line 雪\n",
                })
            })
            .collect::<Vec<_>>();
        let mut reply = json!({ "id": id.full(), "configured": true, "state": {
            "status": "unhealthy", "failing_streak": 4, "runs": checks,
        } });
        let state = parse(&id, &serde_json::to_vec(&reply)?)?.state.unwrap();
        assert_eq!(state.status.as_deref(), Some("unhealthy"));
        assert_eq!(state.failing_streak, Some(4));
        assert_eq!(state.runs.len(), MAX_RUNS);
        assert_eq!(
            state.runs.first().unwrap().exit_code,
            Some((MAX_RUNS + 1) as i64)
        );
        assert_eq!(state.runs.last().unwrap().exit_code, Some(2));
        let run = &state.runs[0];
        assert_eq!(run.started.unwrap().timestamp_subsec_nanos(), 1_020_300);
        assert_eq!(run.output.as_deref(), Some("first line\nsecond line 雪\n"));
        reply["state"] = json!(null);
        let waiting = parse(&id, &serde_json::to_vec(&reply)?)?;
        assert!(waiting.configured && waiting.state.is_none());
        reply["id"] = json!("b".repeat(64));
        assert!(parse(&id, &serde_json::to_vec(&reply)?).is_err());
        Ok(())
    }
}
