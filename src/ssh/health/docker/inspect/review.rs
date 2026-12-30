//! Only typed readings and known states can leave the local inspection.
use super::ContainerDetails;
use chrono::{DateTime, Local, SecondsFormat};

impl ContainerDetails {
    pub fn analysis_excerpt(&self) -> Option<String> {
        let mut values = Vec::new();
        if matches!(
            self.status.as_str(),
            "created" | "restarting" | "running" | "removing" | "paused" | "exited" | "dead"
        ) {
            values.push(format!("Status={}", self.status));
        }
        if let Some(status @ ("starting" | "healthy" | "unhealthy")) = self.health.as_deref() {
            values.push(format!("Health={status}"));
        }
        if self.healthcheck_configured {
            values.push("HealthCheckConfigured=true".into());
        }
        if let Some(code) = self.exit_code {
            values.push(format!("ExitCode={code}"));
        }
        if let Some(oom) = self.oom_killed {
            values.push(format!("OOMKilled={oom}"));
        }
        if let Some(count) = self.restarts {
            values.push(format!("RestartCount={count}"));
        }
        if let Some(policy) = self.restart_policy() {
            values.push(format!("RestartPolicy={policy}"));
        }
        if let Some(auto) = self.auto_remove {
            values.push(format!("AutoRemove={auto}"));
        }
        for (key, value) in [
            ("Created", &self.created),
            ("StartedAt", &self.started),
            ("FinishedAt", &self.finished),
        ] {
            if let Some(time) = value
                .as_deref()
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .filter(|t| t.timestamp() >= 0)
            {
                let local = time
                    .with_timezone(&Local)
                    .to_rfc3339_opts(SecondsFormat::Secs, false);
                values.push(format!("{key}={local}"));
            }
        }
        if let Some(bytes) = self.memory {
            if bytes == 0 {
                values.push("Container memory limit unset".into());
            } else {
                values.push(format!("Container memory limit={bytes} bytes"));
            }
        }
        if let Some(cpus) = self.cpu_limit() {
            values.push(format!("CPU quota={cpus} logical CPUs"));
        }
        (!values.is_empty()).then(|| format!(
            "Docker container · One inspection\nIdentity and free text omitted. Missing fields are unknown.\n\n{}",
            values.join("\n")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn container_review_retains_exit_evidence_and_only_known_properties() {
        let details: ContainerDetails = serde_json::from_value(json!({
            "id": "private", "name": "private", "image": "private", "image_id": "private",
            "status": "exited", "exit_code": 137, "oom_killed": true, "health": "unhealthy",
            "restarts": 2, "restart_policy": "on-failure", "restart_max_retries": 3,
            "memory": 4096, "cpu_quota": 50000, "cpu_period": 100000,
            "started": "2026-12-25T01:02:03Z", "finished": "0001-01-01T00:00:00Z",
            "logging_driver": "private", "cpuset": "private", "network_mode": "private",
            "mounts": [{"kind":"bind", "source":"/private", "destination":"/private"}],
            "networks": [{"name":"private", "ipv4":"192.0.2.1"}]
        }))
        .unwrap();
        let text = details.analysis_excerpt().unwrap();
        for field in [
            "Status=exited",
            "ExitCode=137",
            "OOMKilled=true",
            "Health=unhealthy",
            "RestartCount=2",
            "RestartPolicy=on-failure:3",
            "Container memory limit=4096 bytes",
            "CPU quota=0.5 logical CPUs",
        ] {
            assert!(text.lines().any(|s| s == field), "{field}");
        }
        assert!(text.contains("StartedAt="));
        for field in ["private", "192.0.2.1", "FinishedAt="] {
            assert!(!text.contains(field));
        }
    }

    #[test]
    fn container_review_skips_arbitrary_remote_strings_and_distinguishes_zeroes() {
        let mut details: ContainerDetails = serde_json::from_value(json!({
            "id":"private", "name":"private", "status":"private", "health":"private",
            "restart_policy":"private", "restart_max_retries":0, "created":"private",
            "mounts":[], "networks":[]
        }))
        .unwrap();
        assert!(details.analysis_excerpt().is_none());
        details.memory = Some(0);
        details.restarts = Some(0);
        assert_eq!(
            details
                .analysis_excerpt()
                .unwrap()
                .split_once("\n\n")
                .unwrap()
                .1,
            "RestartCount=0\nContainer memory limit unset"
        );
    }
}
