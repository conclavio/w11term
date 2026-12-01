use super::{InvocationId, QUERY_DEADLINE, ServiceUnit, Target, triage};
use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use tokio::sync::oneshot;

const PROBE: &str = include_str!("../../health-service-runs.sh");
const MAX_OUTPUT: usize = 2 * 1024 * 1024;
const RUNS: usize = 20;
const RECORDS: usize = 2048;

pub struct ServiceRun {
    pub id: InvocationId,
    pub first: DateTime<Utc>,
    pub last: DateTime<Utc>,
}

pub struct ServiceRunList {
    pub runs: Vec<ServiceRun>,
    pub scanned_records: Option<usize>,
    pub limited: bool,
}

impl Target {
    pub fn service_runs_blocking(
        self,
        unit: ServiceUnit,
        mut cancel: oneshot::Receiver<()>,
    ) -> Result<ServiceRunList> {
        crate::ssh::NETWORK.block_on(async move {
            tokio::select! {
                biased;
                _ = &mut cancel => bail!("SSH service run query was canceled"),
                result = self.service_runs(&unit) => result,
            }
        })
    }

    pub(crate) async fn service_runs(&self, unit: &ServiceUnit) -> Result<ServiceRunList> {
        let output = self
            .read_on_connection(
                "SSH service runs",
                command(unit)?,
                QUERY_DEADLINE,
                MAX_OUTPUT,
                false,
            )
            .await?;
        parse(&output)
    }
}

fn command(unit: &ServiceUnit) -> Result<String> {
    ensure!(unit.has_journal(), "Select a specific service instance");
    Ok(format!(
        "/bin/sh -c {} w11term-health-service-runs {} {} {}",
        triage::quote(PROBE),
        triage::quote(unit.name()),
        RUNS + 1,
        RECORDS + 1,
    ))
}

fn parse(output: &[u8]) -> Result<ServiceRunList> {
    let text = std::str::from_utf8(output).context("Service run details are not UTF-8")?;
    let (format, body) = text
        .split_once('\n')
        .context("Missing service run format")?;
    match format {
        "invocations" => parse_invocations(body),
        "records" => scan_records(body),
        _ => bail!("Invalid service run format"),
    }
}

#[derive(Deserialize)]
struct Invocation {
    invocation_id: String,
    first_entry: u64,
    last_entry: u64,
}

fn parse_invocations(body: &str) -> Result<ServiceRunList> {
    let mut response: Vec<Invocation> =
        serde_json::from_str(body).context("Invalid systemd invocation list")?;
    ensure!(response.len() <= RUNS + 1, "Too many systemd invocations");
    let limited = response.len() > RUNS;
    response.truncate(RUNS);
    let mut seen = HashSet::new();
    let runs = response
        .into_iter()
        .map(|entry| {
            let id = InvocationId::parse(&entry.invocation_id).context("Invalid invocation ID")?;
            ensure!(seen.insert(id.clone()), "Duplicate invocation ID");
            Ok(ServiceRun {
                id,
                first: timestamp(entry.first_entry.min(entry.last_entry))?,
                last: timestamp(entry.first_entry.max(entry.last_entry))?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(ServiceRunList {
        runs,
        scanned_records: None,
        limited,
    })
}

fn scan_records(body: &str) -> Result<ServiceRunList> {
    let mut rows = body.lines();
    let mut index = HashMap::<InvocationId, usize>::new();
    let mut runs: Vec<ServiceRun> = Vec::new();
    let mut scanned_records = 0;
    let mut limited = false;
    for line in rows.by_ref().take(RECORDS) {
        scanned_records += 1;
        let record: Value =
            serde_json::from_str(line).context("Invalid journal invocation metadata")?;
        let id = [
            "_SYSTEMD_INVOCATION_ID",
            "OBJECT_SYSTEMD_INVOCATION_ID",
            "INVOCATION_ID",
            "USER_INVOCATION_ID",
        ]
        .into_iter()
        .find_map(|key| record[key].as_str().and_then(InvocationId::parse));
        let Some(id) = id else { continue };
        let micros = record["__REALTIME_TIMESTAMP"]
            .as_str()
            .context("Missing journal timestamp")?
            .parse()?;
        let time = timestamp(micros)?;
        if let Some(&position) = index.get(&id) {
            let run = &mut runs[position];
            run.first = run.first.min(time);
            run.last = run.last.max(time);
        } else if runs.len() < RUNS {
            index.insert(id.clone(), runs.len());
            runs.push(ServiceRun {
                id,
                first: time,
                last: time,
            });
        } else {
            limited = true;
        }
    }
    limited |= rows.next().is_some();
    Ok(ServiceRunList {
        runs,
        scanned_records: Some(scanned_records),
        limited,
    })
}

fn timestamp(micros: u64) -> Result<DateTime<Utc>> {
    DateTime::from_timestamp_micros(i64::try_from(micros)?).context("Invalid journal timestamp")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_native_newest_first_invocation_table() -> Result<()> {
        let rows = parse(br#"invocations
[
  {"index":0,"invocation_id":"22222222222222222222222222222222","first_entry":1767225900000000,"last_entry":1767226200000000},
  {"index":-1,"invocation_id":"11111111111111111111111111111111","first_entry":1767222300000000,"last_entry":1767222301000000}
]
"#)?;
        assert_eq!(rows.scanned_records, None);
        assert_eq!(rows.runs[0].id.as_str(), "2".repeat(32));
        assert_eq!(rows.runs[1].id.as_str(), "1".repeat(32));
        assert_eq!(rows.runs[0].last.timestamp(), 1_767_226_200);
        let unit = ServiceUnit::parse(r"api@host\x2dname.service")?;
        assert!(
            command(&unit)?
                .ends_with(r" w11term-health-service-runs 'api@host\x2dname.service' 21 2049")
        );
        Ok(())
    }

    #[test]
    fn groups_observed_entries_without_guessing_ambiguous_ids() -> Result<()> {
        let rows = parse(br#"records
{"__REALTIME_TIMESTAMP":"1767226200000000","_SYSTEMD_INVOCATION_ID":"22222222222222222222222222222222"}
{"__REALTIME_TIMESTAMP":"1767226199000000","INVOCATION_ID":["11111111111111111111111111111111","22222222222222222222222222222222"]}
{"__REALTIME_TIMESTAMP":"1767225900000000","INVOCATION_ID":"22222222222222222222222222222222"}
{"__REALTIME_TIMESTAMP":"1767222300000000","OBJECT_SYSTEMD_INVOCATION_ID":"11111111111111111111111111111111"}
"#)?;
        assert_eq!(rows.scanned_records, Some(4));
        assert_eq!(rows.runs.len(), 2);
        assert_eq!(rows.runs[0].first.timestamp(), 1_767_225_900);
        assert_eq!(rows.runs[0].last.timestamp(), 1_767_226_200);
        assert_eq!(rows.runs[1].first.timestamp(), 1_767_222_300);
        assert!(parse(b"records\ncorrupt\n").is_err());
        assert!(parse(b"records\n")?.runs.is_empty());
        Ok(())
    }
}
