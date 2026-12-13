use super::{
    Container, ContainerId, DEADLINE, Target, disk_usage::size_order, valid_compose_project,
};
use crate::ssh::health::{
    HISTORY_INTERVAL,
    record::sample_recording_slot,
    saved::docker_usage::{Endpoint, GapReason, Reading, Recording, Report, Row, Scope, Sort},
    validate_record_duration,
};
use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, FixedOffset, Local, Utc};
use serde::{Deserialize, Deserializer};
use std::{
    borrow::Cow,
    cmp::Ordering,
    collections::{HashMap, HashSet},
};
use tokio::{
    sync::oneshot,
    time::{self, Instant},
};

const MAX_OUTPUT: usize = 8 * 1024;
const COMMAND: &str =
    "LC_ALL=C docker container stats --no-stream --no-trunc --format '{{json .}}' --";
pub const CONTAINER_USAGE_LIMIT: usize = 32;

#[derive(Debug, Deserialize)]
pub struct ContainerUsage {
    #[serde(rename = "ID")]
    id: String,
    #[serde(rename = "CPUPerc", default, deserialize_with = "deserialize_counter")]
    pub cpu: String,
    #[serde(rename = "MemUsage", default, deserialize_with = "deserialize_counter")]
    pub memory: String,
    #[serde(rename = "MemPerc", default, deserialize_with = "deserialize_counter")]
    pub memory_percent: String,
    #[serde(rename = "NetIO", default, deserialize_with = "deserialize_counter")]
    pub network: String,
    #[serde(rename = "BlockIO", default, deserialize_with = "deserialize_counter")]
    pub block_io: String,
    #[serde(rename = "PIDs", default, deserialize_with = "deserialize_counter")]
    pub pids: String,
}

fn deserialize_counter<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    Ok(Option::<String>::deserialize(deserializer)?.unwrap_or_default())
}

impl ContainerUsage {
    pub fn cpu_basis_points(&self) -> Option<u64> {
        basis_points(&self.cpu)
    }

    pub fn memory_basis_points(&self) -> Option<u64> {
        self.memory_counters()[1]?;
        basis_points(&self.memory_percent)
    }

    pub fn memory_used_bytes(&self) -> Option<u64> {
        self.memory_counters()[0].map(|(_, value)| value)
    }

    pub fn tasks(&self) -> Option<u64> {
        self.pids.trim().parse().ok()
    }

    pub fn cpu_display(&self) -> &str {
        self.cpu_basis_points()
            .map_or("Unavailable", |_| self.cpu.trim())
    }

    pub fn memory_display(&self) -> Cow<'_, str> {
        match self.memory_counters() {
            [Some(_), Some(_)] => Cow::Borrowed(self.memory.trim()),
            [Some((used, _)), None] => Cow::Borrowed(used),
            [None, Some((limit, _))] => Cow::Owned(format!("Unavailable / {limit}")),
            [None, None] => Cow::Borrowed("Unavailable"),
        }
    }

    pub fn network_display(&self) -> Cow<'_, str> {
        io_display(&self.network)
    }

    pub fn block_io_display(&self) -> Cow<'_, str> {
        io_display(&self.block_io)
    }

    fn memory_counters(&self) -> [Option<(&str, u64)>; 2] {
        let (used, limit) = self.memory.split_once('/').unwrap_or((&self.memory, ""));
        let limit = binary_size(limit).filter(|(_, value)| *value != 0);
        // Docker can format unavailable memory as two zeroes. A real zero
        // reading against a known limit must still count in charts and budgets.
        let used = binary_size(used).filter(|(_, value)| *value != 0 || limit.is_some());
        [used, limit]
    }

    fn available(&self) -> bool {
        // Docker can emit an all-zero row for an inactive container. A missing
        // memory counter doesn't disqualify a reading from another metric.
        self.memory_counters().iter().any(Option::is_some)
            || self.cpu_basis_points().is_some_and(|cpu| cpu != 0)
            || self.tasks().is_some_and(|tasks| tasks != 0)
            || [&self.network, &self.block_io]
                .into_iter()
                .flat_map(|text| io_counters(text).into_iter().flatten())
                .any(|(_, bytes)| bytes > 0.0)
    }
}

fn binary_size(text: &str) -> Option<(&str, u64)> {
    let text = text.trim();
    let unit_start = text
        .trim_end_matches(|ch: char| ch.is_ascii_alphabetic())
        .len();
    let (amount, unit) = text.split_at(unit_start);
    let power = ["B", "KiB", "MiB", "GiB", "TiB", "PiB", "EiB"]
        .iter()
        .position(|&suffix| suffix == unit)?;
    let bytes = amount.trim_end().parse::<f64>().ok()? * (1_u64 << (10 * power)) as f64;
    (bytes >= 0.0 && bytes < u64::MAX as f64).then(|| (text, bytes.round() as u64))
}

fn io_counters(text: &str) -> [Option<(&str, f64)>; 2] {
    let Some((left, right)) = text.split_once('/') else {
        return [None, None];
    };
    [left.trim(), right.trim()].map(|value| size_order(value).flatten().map(|bytes| (value, bytes)))
}

fn io_display(text: &str) -> Cow<'_, str> {
    match io_counters(text) {
        [Some(_), Some(_)] => Cow::Borrowed(text.trim()),
        [Some((left, _)), None] => Cow::Owned(format!("{left} / Unavailable")),
        [None, Some((right, _))] => Cow::Owned(format!("Unavailable / {right}")),
        [None, None] => Cow::Borrowed("Unavailable"),
    }
}

pub struct ContainerUsageSnapshot {
    pub sampled_at: DateTime<Utc>,
    pub readings: HashMap<ContainerId, ContainerUsage>,
}

impl ContainerUsageSnapshot {
    pub fn compare_subjects(
        &self,
        sort: Sort,
        (left_id, left_name): (&ContainerId, &str),
        (right_id, right_name): (&ContainerId, &str),
    ) -> Ordering {
        let value = |id| {
            self.readings
                .get(id)
                .and_then(|reading| sort.live_value(reading))
        };
        value(right_id)
            .cmp(&value(left_id))
            .then_with(|| left_name.cmp(right_name))
            .then_with(|| left_id.full().cmp(right_id.full()))
    }
}

impl Target {
    pub fn container_usage_blocking(
        self,
        id: ContainerId,
        cancel: oneshot::Receiver<()>,
    ) -> Result<Option<ContainerUsage>> {
        let bytes = self.read_blocking(
            "SSH Docker container usage",
            command(std::slice::from_ref(&id)),
            DEADLINE,
            MAX_OUTPUT,
            cancel,
        )?;
        parse(&id, &bytes)
    }

    pub fn container_usage_snapshot_blocking(
        self,
        ids: &[ContainerId],
        mut cancel: oneshot::Receiver<()>,
    ) -> Result<ContainerUsageSnapshot> {
        super::super::super::NETWORK.block_on(async {
            tokio::select! {
                biased;
                _ = &mut cancel => anyhow::bail!("SSH Docker container usage snapshot was canceled"),
                result = self.container_usage_snapshot(ids) => result,
            }
        })
    }

    async fn container_usage_snapshot(
        &self,
        ids: &[ContainerId],
    ) -> Result<ContainerUsageSnapshot> {
        let expected = ids.iter().map(ContainerId::full).collect::<HashSet<_>>();
        ensure!(
            (1..=CONTAINER_USAGE_LIMIT).contains(&ids.len()) && expected.len() == ids.len(),
            "Select between 1 and {CONTAINER_USAGE_LIMIT} distinct Docker containers"
        );
        let bytes = self
            .read_on_connection(
                "SSH Docker container usage snapshot",
                command(ids),
                DEADLINE,
                MAX_OUTPUT * ids.len(),
                false,
            )
            .await?;
        Ok(ContainerUsageSnapshot {
            sampled_at: Utc::now(),
            readings: parse_snapshot(&expected, &bytes)?,
        })
    }

    pub(crate) async fn capture_docker_usage(&self, scope: Scope, sort: Sort) -> Result<Report> {
        let (sampled_at, containers) = self.sample_docker_usage(&scope, sort).await?;
        Ok(Report::new(
            self.docker_usage_endpoint(),
            sampled_at,
            false,
            scope,
            sort,
            containers,
        ))
    }

    pub fn record_docker_usage_blocking(
        self,
        scope: Scope,
        sort: Sort,
        seconds: u64,
        mut cancel: tokio::sync::oneshot::Receiver<()>,
    ) -> Result<Recording> {
        crate::ssh::NETWORK.block_on(async {
            tokio::select! {
                biased;
                _ = &mut cancel => bail!("Docker usage recording canceled"),
                result = self.record_docker_usage(scope, sort, seconds) => result,
            }
        })
    }

    pub(crate) async fn record_docker_usage(
        &self,
        scope: Scope,
        sort: Sort,
        seconds: u64,
    ) -> Result<Recording> {
        validate_record_duration(seconds)?;
        let _recording = self.link.try_lock_health_recording()?;
        let start = Instant::now();
        let mut recording = Recording::new(
            self.docker_usage_endpoint(),
            scope,
            sort,
            Local::now().fixed_offset(),
            seconds,
        );
        let mut lease = self.lease.clone();
        let slots = seconds / HISTORY_INTERVAL.as_secs() + 1;
        for slot in 0..slots as u32 {
            let scheduled = start + HISTORY_INTERVAL * slot;
            if slot != 0 {
                tokio::select! {
                    biased;
                    _ = lease.changed() => bail!("The selected SSH connection closed or changed"),
                    _ = time::sleep_until(scheduled) => {}
                }
            }
            // The baseline needs both the container inventory and its stats.
            // Keep their combined read budget without extending later slots.
            let slot_budget = if slot == 0 {
                DEADLINE * 2
            } else {
                HISTORY_INTERVAL
            };
            let result = sample_recording_slot(
                scheduled + slot_budget,
                self.sample_docker_usage(&recording.scope, sort),
            )
            .await;
            ensure!(
                matches!(lease.has_changed(), Ok(false)),
                "The selected SSH connection closed or changed"
            );
            match result {
                Ok(Some((timestamp, containers))) => recording.push_capture(timestamp, containers),
                Ok(None) if slot == 0 => bail!("Taking the first Docker usage sample timed out"),
                Ok(None) => recording.push_gap(GapReason::MissedInterval),
                Err(error) if slot == 0 => {
                    return Err(error).context("Taking the first Docker usage sample");
                }
                Err(_) => recording.push_gap(GapReason::CaptureFailed),
            }
        }
        ensure!(
            matches!(lease.has_changed(), Ok(false)),
            "The selected SSH connection closed or changed"
        );
        Ok(recording)
    }

    fn docker_usage_endpoint(&self) -> Endpoint {
        let (host, user, port) = self.endpoint();
        Endpoint {
            host: host.into(),
            user: user.into(),
            port,
        }
    }

    async fn sample_docker_usage(
        &self,
        scope: &Scope,
        sort: Sort,
    ) -> Result<(DateTime<FixedOffset>, Vec<Row>)> {
        ensure!(
            scope
                .compose_project
                .as_deref()
                .is_none_or(valid_compose_project),
            "Choose a valid Docker Compose project name"
        );
        ensure!(
            scope.compose_service.as_ref().is_none_or(|service| {
                scope.compose_project.is_some() && !service.trim().is_empty()
            }),
            "A Docker Compose service requires a project and a service name"
        );
        let terms: Vec<_> = scope
            .filter
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        let mut rows = self.containers().await?;
        rows.retain(|container| matches_scope(container, scope, &terms));
        ensure!(
            !rows.is_empty(),
            "No Docker containers match the requested scope"
        );
        ensure!(
            rows.len() <= CONTAINER_USAGE_LIMIT,
            "Filter the Docker inventory to {CONTAINER_USAGE_LIMIT} or fewer containers"
        );
        let ids: Vec<_> = rows.iter().map(|container| container.id.clone()).collect();
        let snapshot = self.container_usage_snapshot(&ids).await?;
        rows.sort_unstable_by(|left, right| {
            snapshot.compare_subjects(sort, (&left.id, &left.name), (&right.id, &right.name))
        });
        let containers = rows
            .into_iter()
            .map(|container| Row {
                id: container.id.full().into(),
                name: container.name,
                usage: snapshot.readings.get(&container.id).map(Reading::from),
            })
            .collect();
        Ok((
            snapshot.sampled_at.with_timezone(&Local).fixed_offset(),
            containers,
        ))
    }
}

fn matches_scope(container: &Container, scope: &Scope, terms: &[String]) -> bool {
    let compose = container.compose.as_ref();
    let member_matches = scope.compose_project.as_ref().is_none_or(|project| {
        compose.is_some_and(|member| {
            member.project == *project
                && scope.compose_service.as_ref().is_none_or(|service| {
                    !member.one_off && member.service.as_ref() == Some(service)
                })
        })
    });
    member_matches
        && (terms.is_empty() || {
            let (status, description) = container.inventory_labels();
            let haystack = [
                container.name.as_str(),
                container.id.full(),
                &status,
                &description,
                compose.map_or("", |member| member.project.as_str()),
            ]
            .join(" ")
            .to_lowercase();
            terms.iter().all(|term| haystack.contains(term))
        })
}

fn command(ids: &[ContainerId]) -> String {
    let ids = ids
        .iter()
        .map(ContainerId::full)
        .collect::<Vec<_>>()
        .join(" ");
    format!("{COMMAND} {ids}")
}

fn parse(id: &ContainerId, bytes: &[u8]) -> Result<Option<ContainerUsage>> {
    let reading: ContainerUsage =
        serde_json::from_slice(bytes).context("Invalid Docker usage reading")?;
    ensure!(
        reading.id == id.full(),
        "Docker no longer reports the selected container ID"
    );
    Ok(reading.available().then_some(reading))
}

fn parse_snapshot(
    expected: &HashSet<&str>,
    bytes: &[u8],
) -> Result<HashMap<ContainerId, ContainerUsage>> {
    let mut seen = HashSet::new();
    let mut readings = HashMap::new();
    for line in std::str::from_utf8(bytes)
        .context("Invalid Docker usage output")?
        .lines()
    {
        if line.trim().is_empty() {
            continue;
        }
        let reading: ContainerUsage =
            serde_json::from_str(line).context("Invalid Docker usage reading")?;
        ensure!(
            expected.contains(reading.id.as_str()) && seen.insert(reading.id.clone()),
            "Docker returned an unexpected or duplicate container ID in the usage snapshot"
        );
        if reading.available() {
            readings.insert(ContainerId::parse(reading.id.clone())?, reading);
        }
    }
    Ok(readings)
}

fn basis_points(percent: &str) -> Option<u64> {
    let percent = percent.trim().strip_suffix('%')?;
    let (whole, fraction) = percent.split_once('.').unwrap_or((percent, ""));
    let whole = whole.parse::<u64>().ok()?.checked_mul(100)?;
    let fraction = match fraction.as_bytes() {
        [] => 0,
        [tens @ b'0'..=b'9'] => u64::from(tens - b'0') * 10,
        [tens @ b'0'..=b'9', ones @ b'0'..=b'9'] => {
            u64::from(tens - b'0') * 10 + u64::from(ones - b'0')
        }
        _ => return None,
    };
    whole.checked_add(fraction)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn usage_capture_matches_inventory_terms_and_selects_only_service_replicas() -> Result<()> {
        let mut record = json!({
            "ID": "a".repeat(64), "Names": "gateway-1", "Image": "nginx:latest",
            "State": "running", "Status": "Up 1 minute", "Ports": "443/tcp",
            "ComposeProject": "edge", "ComposeService": "gateway", "ComposeOneOff": "False"
        });
        let first = record.to_string();
        record["ID"] = json!("b".repeat(64));
        record["Names"] = json!("gateway-task");
        record["ComposeOneOff"] = json!("True");
        let rows = super::super::parse(format!("{first}\n{record}").as_bytes())?;
        let terms = ["nginx", "443/tcp"].map(str::to_owned);
        let mut scope = Scope {
            compose_project: Some("edge".into()),
            ..Scope::default()
        };
        assert!(rows.iter().all(|row| matches_scope(row, &scope, &terms)));
        scope.compose_service = Some("gateway".into());
        let matches: Vec<_> = rows
            .iter()
            .filter(|row| matches_scope(row, &scope, &terms))
            .map(|row| row.name.as_str())
            .collect();
        assert_eq!(matches, ["gateway-1"]);
        assert!(!matches_scope(&rows[0], &scope, &["alpine".into()]));
        Ok(())
    }

    #[test]
    fn requires_one_full_matching_id_and_distinguishes_inactivity_from_idle() -> Result<()> {
        let id = ContainerId::parse("a".repeat(64))?;
        assert_eq!(
            command(std::slice::from_ref(&id)),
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
            let partial = parse(&id, &serde_json::to_vec(&output)?)?.unwrap();
            assert_eq!(partial.cpu_basis_points(), Some(0));
            assert_eq!(partial.tasks(), Some(3));
            assert_eq!(partial.memory_used_bytes(), None);
            assert_eq!(partial.memory_basis_points(), None);
            assert_eq!(partial.memory_display(), "Unavailable");
        }
        let single = output.to_string();
        assert!(parse(&id, format!("{single}\n{single}").as_bytes()).is_err());
        output["ID"] = json!("b".repeat(64));
        assert!(parse(&id, &serde_json::to_vec(&output)?).is_err());
        Ok(())
    }

    #[test]
    fn preserves_io_and_used_memory_without_assuming_other_counters() -> Result<()> {
        let id = ContainerId::parse("a".repeat(64))?;
        let mut output = json!({"ID": id.full(), "NetIO": "-- / 3.2kB", "PIDs": null});
        let partial = parse(&id, output.to_string().as_bytes())?.unwrap();
        assert_eq!(partial.cpu_basis_points(), None);
        assert_eq!(partial.cpu_display(), "Unavailable");
        assert_eq!(partial.memory_display(), "Unavailable");
        assert_eq!(partial.network_display(), "Unavailable / 3.2kB");
        assert_eq!(partial.block_io_display(), "Unavailable");
        assert_eq!(partial.tasks(), None);

        output["NetIO"] = json!("-- / 0B");
        assert!(parse(&id, output.to_string().as_bytes())?.is_none());
        output["MemUsage"] = json!("32 MiB / 0B");
        output["MemPerc"] = json!("0.00%");
        let partial = parse(&id, output.to_string().as_bytes())?.unwrap();
        assert_eq!(partial.memory_used_bytes(), Some(32 * 1024 * 1024));
        assert_eq!(partial.memory_basis_points(), None);
        assert_eq!(partial.memory_display(), "32 MiB");

        output["MemUsage"] = json!("0 B / 128MiB");
        let idle = parse(&id, output.to_string().as_bytes())?.unwrap();
        assert_eq!(idle.memory_used_bytes(), Some(0));
        assert_eq!(idle.memory_basis_points(), Some(0));
        assert_eq!(idle.memory_display(), "0 B / 128MiB");
        Ok(())
    }

    #[test]
    fn ranks_docker_units_and_discards_unreported_rows_without_mixing_ids() -> Result<()> {
        let first = ContainerId::parse("a".repeat(64))?;
        let stopped = ContainerId::parse("b".repeat(64))?;
        let absent = ContainerId::parse("c".repeat(64))?;
        let ids = [first.full(), stopped.full(), absent.full()]
            .into_iter()
            .collect();
        let running = json!({
            "ID": first.full(), "CPUPerc": "218.75%", "MemUsage": "1.25GiB / 4GiB",
            "MemPerc": "31.25%", "NetIO": "--", "BlockIO": "--", "PIDs": "3",
        });
        let stopped_row = json!({
            "ID": stopped.full(), "CPUPerc": "0.00%", "MemUsage": "0B / 0B",
            "MemPerc": "0.00%", "NetIO": "--", "BlockIO": "--", "PIDs": "0",
        });
        let readings = parse_snapshot(&ids, format!("{stopped_row}\n{running}\n").as_bytes())?;
        assert_eq!(readings.len(), 1);
        let reading = &readings[&first];
        assert_eq!(reading.cpu_basis_points(), Some(21_875));
        assert_eq!(reading.memory_basis_points(), Some(3_125));
        assert_eq!(reading.memory_used_bytes(), Some(1_342_177_280));
        assert!(parse_snapshot(&ids, format!("{stopped_row}\n{stopped_row}").as_bytes()).is_err());
        let mut extra = running.clone();
        extra["ID"] = json!("d".repeat(64));
        assert!(parse_snapshot(&ids, extra.to_string().as_bytes()).is_err());
        for value in ["--", "-1.00%", "NaN%", "1.0.0%", "18446744073709551615%"] {
            assert_eq!(basis_points(value), None, "{value}");
        }
        assert_eq!(basis_points("0.0%"), Some(0));
        assert_eq!(basis_points("8%"), Some(800));

        let cpu_only = json!({"ID": stopped.full(), "CPUPerc": "500.00%", "MemUsage": "0B / 0B"});
        let snapshot = ContainerUsageSnapshot {
            sampled_at: DateTime::from_timestamp(0, 0).unwrap(),
            readings: parse_snapshot(&ids, format!("{running}\n{cpu_only}").as_bytes())?,
        };
        assert_eq!(snapshot.readings[&stopped].cpu_basis_points(), Some(50_000));
        assert_eq!(snapshot.readings[&stopped].memory_basis_points(), None);
        let subjects = ((&first, "first"), (&stopped, "second"));
        assert_eq!(
            snapshot.compare_subjects(Sort::Cpu, subjects.0, subjects.1),
            Ordering::Greater
        );
        assert_eq!(
            snapshot.compare_subjects(Sort::Memory, subjects.0, subjects.1),
            Ordering::Less
        );
        Ok(())
    }
}
