use super::{ContainerId, DEADLINE, Target};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use tokio::sync::oneshot;

const MAX_OUTPUT: usize = 8 * 1024;

#[derive(Debug, Deserialize)]
pub struct ContainerUsage {
    #[serde(rename = "ID")]
    id: String,
    #[serde(rename = "CPUPerc")]
    pub cpu: String,
    #[serde(rename = "MemUsage")]
    pub memory: String,
    #[serde(rename = "MemPerc")]
    pub memory_percent: String,
    #[serde(rename = "NetIO")]
    pub network: String,
    #[serde(rename = "BlockIO")]
    pub block_io: String,
    #[serde(rename = "PIDs")]
    pub pids: String,
}

impl Target {
    pub fn container_usage_blocking(
        self,
        id: ContainerId,
        cancel: oneshot::Receiver<()>,
    ) -> Result<Option<ContainerUsage>> {
        let bytes = self.read_blocking(
            "SSH Docker container usage",
            command(&id),
            DEADLINE,
            MAX_OUTPUT,
            cancel,
        )?;
        parse(&id, &bytes)
    }
}

fn command(id: &ContainerId) -> String {
    format!(
        "LC_ALL=C docker container stats --no-stream --no-trunc --format '{{{{json .}}}}' -- {}",
        id.full()
    )
}

fn parse(id: &ContainerId, bytes: &[u8]) -> Result<Option<ContainerUsage>> {
    let reading: ContainerUsage =
        serde_json::from_slice(bytes).context("Invalid Docker usage reading")?;
    ensure!(
        reading.id == id.full(),
        "Docker no longer reports the selected container ID"
    );
    // Stopped containers can return zeroes for all counters. The missing
    // memory limit distinguishes those rows from a running Linux container.
    let unavailable = matches!(reading.memory.as_str(), "0B / 0B" | "-- / --" | "--" | "");
    Ok((!unavailable).then_some(reading))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn requires_one_full_matching_id_and_distinguishes_inactivity_from_idle() -> Result<()> {
        let id = ContainerId::parse("a".repeat(64))?;
        assert_eq!(
            command(&id),
            format!(
                "LC_ALL=C docker container stats --no-stream --no-trunc --format '{{{{json .}}}}' -- {}",
                id.full()
            )
        );
        let mut output = json!({
            "ID": id.full(), "CPUPerc": "0.00%", "MemUsage": "32MiB / 256MiB",
            "MemPerc": "12.50%", "NetIO": "0B / 0B", "BlockIO": "0B / 0B", "PIDs": "3",
        });
        let reading = parse(&id, &serde_json::to_vec(&output)?)?.unwrap();
        assert_eq!(reading.cpu, "0.00%");
        assert_eq!(reading.memory, "32MiB / 256MiB");
        for unavailable in ["0B / 0B", "-- / --"] {
            output["MemUsage"] = json!(unavailable);
            assert!(parse(&id, &serde_json::to_vec(&output)?)?.is_none());
        }
        let single = output.to_string();
        assert!(parse(&id, format!("{single}\n{single}").as_bytes()).is_err());
        output["ID"] = json!("b".repeat(64));
        assert!(parse(&id, &serde_json::to_vec(&output)?).is_err());
        Ok(())
    }
}
