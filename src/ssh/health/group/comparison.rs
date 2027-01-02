use super::report::{Host, Report};
use crate::{
    diagnostic_text::{bytes, markdown_literal, safe_text},
    ssh::Endpoint,
};
use anyhow::{Context, Result};
use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, BufWriter, Write},
    path::Path,
};

mod gate;
pub(in crate::ssh::health::group) use gate::Checks;
pub use gate::{
    BaselineMatch, CheckReport, Limits, SavedCheck, SavedHostReview, VerdictChange,
    VerdictComparison,
};
pub(in crate::ssh::health) use gate::{CHECK_KIND, CHECK_MAX_BYTES};

#[derive(Serialize)]
pub struct Comparison {
    kind: &'static str,
    schema_version: u32,
    baseline: Check,
    current: Check,
    #[serde(skip)]
    baseline_sha256: String,
    hosts: Vec<HostChange>,
}

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct Check {
    group: String,
    completed_at: String,
    #[serde(skip)]
    local_completed_at: String,
}

#[derive(Clone, Serialize)]
pub struct HostChange {
    name: String,
    endpoint: String,
    #[serde(flatten)]
    outcome: Outcome,
}

#[derive(Clone, Copy)]
pub struct HostDeltas {
    pub cpu_percent_points: Option<i16>,
    pub memory_used_bytes: i128,
    pub load_one_minute: f64,
    pub root_available_bytes: Option<i128>,
    pub root_free_inodes: Option<i128>,
}

#[derive(Clone, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum Outcome {
    Compared {
        cpu_delta_percent_points: Option<i16>,
        memory_used_delta_bytes: i128,
        load_one_minute_delta: f64,
        #[serde(skip_serializing_if = "Option::is_none")]
        root_available_delta_bytes: Option<i128>,
        #[serde(skip_serializing_if = "Option::is_none")]
        root_free_delta_inodes: Option<i128>,
        #[serde(skip_serializing_if = "Option::is_none")]
        uptime_delta_seconds: Option<i128>,
    },
    ReadingUnavailable {
        baseline_error: Option<String>,
        current_error: Option<String>,
    },
    OnlyInCurrent {
        current_error: Option<String>,
    },
    OnlyInBaseline {
        baseline_error: Option<String>,
    },
    AmbiguousEndpoint {
        baseline_entries: usize,
        current_entries: usize,
    },
}

fn by_endpoint(report: &Report) -> Result<BTreeMap<Endpoint, Vec<&Host>>> {
    let mut hosts = BTreeMap::<_, Vec<_>>::new();
    for host in &report.hosts {
        hosts
            .entry(host.key().context("Invalid SSH endpoint in group report")?)
            .or_default()
            .push(host);
    }
    Ok(hosts)
}

impl Comparison {
    pub fn open(baseline: &Path, current: &Path) -> Result<Self> {
        let baseline =
            Report::load(baseline).context("Loading the baseline group Health report")?;
        let current = Report::load(current).context("Loading the current group Health report")?;
        Self::new(&baseline, &current)
    }

    pub fn new(baseline: &Report, current: &Report) -> Result<Self> {
        let before = by_endpoint(baseline)?;
        let after = by_endpoint(current)?;
        let mut seen = BTreeSet::new();
        let mut hosts = Vec::new();
        for host in current.hosts.iter().chain(&baseline.hosts) {
            let key = host.key().context("Invalid SSH endpoint in group report")?;
            let old = before.get(&key).map_or(&[][..], Vec::as_slice);
            let new = after.get(&key).map_or(&[][..], Vec::as_slice);
            if !seen.insert(key) {
                continue;
            }
            let outcome = match (old, new) {
                ([old], [new]) => compare_readings(old, new),
                ([], [new]) => Outcome::OnlyInCurrent {
                    current_error: new.error.clone(),
                },
                ([old], []) => Outcome::OnlyInBaseline {
                    baseline_error: old.error.clone(),
                },
                (old, new) => Outcome::AmbiguousEndpoint {
                    baseline_entries: old.len(),
                    current_entries: new.len(),
                },
            };
            hosts.push(HostChange {
                name: host.name.clone(),
                endpoint: host.endpoint.clone(),
                outcome,
            });
        }
        Ok(Self {
            kind: "w11term-ssh-group-health-comparison",
            schema_version: 1,
            baseline: Check::new(baseline)?,
            current: Check::new(current)?,
            baseline_sha256: baseline_digest(baseline)?,
            hosts,
        })
    }

    pub fn baseline_caption(&self) -> String {
        self.baseline.caption("Baseline")
    }

    pub(super) fn matches_baseline(&self, baseline: &Check, digest: &str) -> bool {
        self.baseline.same_source(baseline) && self.baseline_sha256 == digest
    }

    pub fn current_caption(&self) -> String {
        self.current.caption("Current")
    }

    pub fn hosts(&self) -> &[HostChange] {
        &self.hosts
    }

    pub fn write_json(&self, output: impl Write) -> io::Result<()> {
        let mut output = BufWriter::new(output);
        serde_json::to_writer_pretty(&mut output, self)?;
        output.write_all(b"\n")?;
        output.flush()
    }

    pub fn write_markdown(&self, mut output: impl Write) -> io::Result<()> {
        writeln!(output, "# SSH group Health comparison\n")?;
        writeln!(
            output,
            "- {}",
            markdown_literal(&safe_text(&self.baseline_caption()))
        )?;
        writeln!(
            output,
            "- {}",
            markdown_literal(&safe_text(&self.current_caption()))
        )?;
        for host in &self.hosts {
            writeln!(
                output,
                "\n## {}\n",
                markdown_literal(&safe_text(&host.title()))
            )?;
            for line in host.detail().lines() {
                writeln!(output, "- {}", markdown_literal(&safe_text(line)))?;
            }
        }
        Ok(())
    }
}

pub(super) fn baseline_digest(baseline: &Report) -> Result<String> {
    let mut digest = Sha256::new();
    digest.update(serde_json::to_vec(baseline)?);
    Ok(crate::sftp::digest_hex(digest))
}

impl Check {
    pub(super) fn new(report: &Report) -> Result<Self> {
        Self {
            group: report.group.clone(),
            completed_at: report.completed_at.clone(),
            local_completed_at: String::new(),
        }
        .localize()
    }

    pub(super) fn localize(mut self) -> Result<Self> {
        self.local_completed_at = DateTime::parse_from_rfc3339(&self.completed_at)
            .context("Invalid SSH group Health completion time")?
            .with_timezone(&Local)
            .format("%Y-%m-%d %H:%M:%S %:z")
            .to_string();
        Ok(self)
    }

    pub(super) fn same_source(&self, other: &Self) -> bool {
        self.group == other.group && self.completed_at == other.completed_at
    }

    pub(super) fn caption(&self, label: &str) -> String {
        format!(
            "{label} · {} · {}",
            safe_text(&self.group),
            self.local_completed_at
        )
    }
}

impl HostChange {
    pub fn title(&self) -> String {
        format!("{} · {}", safe_text(&self.name), safe_text(&self.endpoint))
    }

    pub fn detail(&self) -> String {
        match &self.outcome {
            Outcome::Compared {
                cpu_delta_percent_points,
                memory_used_delta_bytes,
                load_one_minute_delta,
                root_available_delta_bytes,
                root_free_delta_inodes,
                uptime_delta_seconds,
            } => {
                let cpu = cpu_delta_percent_points
                    .map_or_else(|| "unavailable".into(), |value| format!("{value:+} pp"));
                let ram = signed_bytes(*memory_used_delta_bytes);
                let disk = match root_available_delta_bytes {
                    Some(0) => " · Root (/) available space unchanged".into(),
                    Some(delta) => format!(" · Root (/) available space {}", signed_bytes(*delta)),
                    None => String::new(),
                };
                let inodes = match root_free_delta_inodes {
                    Some(0) => " · Root (/) free inodes unchanged".into(),
                    Some(delta) => format!(" · Root (/) free inodes {}", signed_count(*delta)),
                    None => String::new(),
                };
                // Reports can be opened in either order. A lower uptime alone
                // does not establish that the host rebooted.
                let uptime = match uptime_delta_seconds {
                    Some(delta) if *delta < 0 => format!(
                        " · Uptime lower by {}",
                        super::uptime_duration(delta.unsigned_abs() as u64)
                    ),
                    _ => String::new(),
                };
                format!(
                    "CPU {cpu} · RAM {ram} used · 1 min load {load_one_minute_delta:+.2}{disk}{inodes}{uptime}"
                )
            }
            Outcome::ReadingUnavailable {
                baseline_error,
                current_error,
            } => {
                let baseline = baseline_error.as_deref().unwrap_or("Reading available");
                let current = current_error.as_deref().unwrap_or("Reading available");
                format!(
                    "Baseline · {}\nCurrent · {}",
                    safe_text(baseline),
                    safe_text(current)
                )
            }
            Outcome::OnlyInCurrent { current_error } => {
                unmatched("Only in current check", current_error.as_deref())
            }
            Outcome::OnlyInBaseline { baseline_error } => {
                unmatched("Only in baseline report", baseline_error.as_deref())
            }
            Outcome::AmbiguousEndpoint {
                baseline_entries,
                current_entries,
            } => format!(
                "Ambiguous endpoint · {baseline_entries} baseline entries · {current_entries} current entries"
            ),
        }
    }
}

fn sign(delta: i128) -> &'static str {
    match delta.cmp(&0) {
        std::cmp::Ordering::Less => "−",
        std::cmp::Ordering::Equal => "",
        std::cmp::Ordering::Greater => "+",
    }
}

fn signed_bytes(delta: i128) -> String {
    format!("{}{}", sign(delta), bytes(delta.unsigned_abs() as u64))
}

fn signed_count(delta: i128) -> String {
    format!("{}{}", sign(delta), delta.unsigned_abs())
}

fn unmatched(label: &str, error: Option<&str>) -> String {
    match error {
        Some(error) => format!("{label}\n{}", safe_text(error)),
        None => label.into(),
    }
}

fn compare_readings(before: &Host, after: &Host) -> Outcome {
    let (Some(old), Some(new)) = (&before.reading, &after.reading) else {
        return Outcome::ReadingUnavailable {
            baseline_error: before.error.clone(),
            current_error: after.error.clone(),
        };
    };
    Outcome::Compared {
        cpu_delta_percent_points: old
            .cpu_percent
            .zip(new.cpu_percent)
            .map(|(old, new)| i16::from(new) - i16::from(old)),
        memory_used_delta_bytes: i128::from(new.memory_used_bytes)
            - i128::from(old.memory_used_bytes),
        load_one_minute_delta: new.load_one_minute - old.load_one_minute,
        uptime_delta_seconds: old
            .uptime_seconds
            .zip(new.uptime_seconds)
            .map(|(old, new)| i128::from(new) - i128::from(old)),
        root_available_delta_bytes: old
            .root_space
            .zip(new.root_space)
            .map(|(old, new)| i128::from(new.available) - i128::from(old.available)),
        root_free_delta_inodes: old
            .root_inodes
            .zip(new.root_inodes)
            .map(|(old, new)| i128::from(new.free()) - i128::from(old.free())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn host(name: &str, endpoint: &str) -> Value {
        json!({
            "name": name,
            "endpoint": endpoint,
            "pane_id": 1,
            "profile": null,
            "status": "sampled",
            "reading": {
                "sampled_at": "2026-01-01T00:00:01.000-08:00",
                "cpu_percent": 20,
                "memory_used_bytes": 2048,
                "memory_total_bytes": 4096,
                "load_one_minute": 0.5,
            },
            "error": null,
        })
    }

    fn document(hosts: Vec<Value>) -> Value {
        json!({
            "kind": "w11term-ssh-group-health",
            "schema_version": 1,
            "group": "Fixture",
            "started_at": "2026-01-01T00:00:00.000-08:00",
            "completed_at": "2026-01-01T00:00:02.000-08:00",
            "sort": "roster",
            "hosts": hosts,
        })
    }

    fn parse(document: &Value) -> Result<Report> {
        Report::parse(&serde_json::to_vec(document)?)
    }

    fn with_root_space(available: u64) -> Value {
        let mut row = host("Web", "pilot@host:22");
        row["reading"]["root_space"] = json!({
            "total_bytes": 8192,
            "used_bytes": 6144 - available,
            "available_bytes": available,
        });
        document(vec![row])
    }

    fn with_root_inodes(total: u64, free: u64) -> Value {
        let mut saved = with_root_space(2048);
        saved["sort"] = json!("root_free_inodes");
        saved["hosts"][0]["reading"]["root_inodes"] = json!({ "total": total, "free": free });
        saved
    }

    #[test]
    fn uptime_deltas_are_optional_and_lower_readings_are_informational() {
        let old = with_root_space(2048);
        let legacy = parse(&old).unwrap();
        assert!(!legacy.hosts()[0].detail().contains("Uptime"));
        assert_eq!(serde_json::to_value(&legacy).unwrap(), old);
        let sample = |seconds: u64| {
            let mut value = old.clone();
            value["hosts"][0]["reading"]["uptime_seconds"] = json!(seconds);
            parse(&value).unwrap()
        };
        let before = sample(86412);
        let after = sample(12);
        for (baseline, current, delta) in [
            (&before, &after, Some(-86400)),
            (&after, &before, Some(86400)),
            (&after, &after, Some(0)),
            (&legacy, &after, None),
            (&after, &legacy, None),
        ] {
            let diff = Comparison::new(baseline, current).unwrap();
            let row = &diff.hosts()[0];
            let value = serde_json::to_value(row).unwrap();
            assert_eq!(
                value.get("uptime_delta_seconds").cloned(),
                delta.map(Value::from)
            );
            let lower = delta.is_some_and(|seconds| seconds < 0);
            assert_eq!(
                row.detail().contains("Uptime lower by 1d 00h 00m 00s"),
                lower
            );
            let mut markdown = Vec::new();
            diff.write_markdown(&mut markdown).unwrap();
            assert_eq!(
                String::from_utf8(markdown)
                    .unwrap()
                    .contains("Uptime lower"),
                lower
            );
            let checks = diff
                .check(&Limits {
                    memory_used_increase_bytes: Some(0),
                    ..Limits::default()
                })
                .unwrap();
            let mut bytes = Vec::new();
            checks.write(&mut bytes).unwrap();
            let reopened = SavedCheck::parse(&bytes).unwrap();
            assert_eq!(reopened.outcome.label(), "Passed");
            assert_eq!(reopened.hosts()[0].detail(), row.detail());
        }
    }

    #[test]
    fn root_inodes_are_optional_and_validated_when_reopening_a_report() {
        let saved = with_root_inodes(10, 7);
        let measured = parse(&saved).unwrap();
        assert_eq!(serde_json::to_value(&measured).unwrap(), saved);
        assert!(
            measured.hosts()[0]
                .detail()
                .contains("Root (/) inodes · 7 of 10 free (30% used)")
        );
        let legacy = parse(&with_root_space(2048)).unwrap();
        assert!(!legacy.hosts()[0].detail().contains("inode"));
        for (before, after) in [(&legacy, &measured), (&measured, &legacy)] {
            let diff = Comparison::new(before, after).unwrap();
            let row = serde_json::to_value(&diff.hosts()[0]).unwrap();
            assert_eq!(row["root_available_delta_bytes"], 0);
            assert!(row.get("root_free_delta_inodes").is_none());
            assert!(!diff.hosts()[0].detail().contains("inode"));
        }
        for (total, free) in [(0, 0), (10, 11), (u64::MAX, 0)] {
            let error = parse(&with_root_inodes(total, free)).err().unwrap();
            assert!(format!("{error:#}").contains("inode counts"));
        }
    }

    #[test]
    fn root_inode_delta_is_exact_in_markdown_and_rechecked_verdicts() {
        let total = u64::MAX - 1;
        let empty = parse(&with_root_inodes(total, total)).unwrap();
        let full = parse(&with_root_inodes(total, 0)).unwrap();
        assert!(
            full.hosts()[0]
                .detail()
                .contains("Root (/) inodes exhausted · 0 of")
        );
        let limits = Limits {
            root_available_drop_bytes: Some(0),
            ..Limits::default()
        };
        for (baseline, current, delta, caption) in [
            (&empty, &full, -i128::from(total), "−18446744073709551614"),
            (&full, &empty, i128::from(total), "+18446744073709551614"),
            (&full, &full, 0, "unchanged"),
        ] {
            let diff = Comparison::new(baseline, current).unwrap();
            let mut markdown = Vec::new();
            diff.write_markdown(&mut markdown).unwrap();
            assert!(
                String::from_utf8(markdown)
                    .unwrap()
                    .contains(&format!("Root (/) free inodes {caption}"))
            );
            let mut bytes = Vec::new();
            diff.check(&limits).unwrap().write(&mut bytes).unwrap();
            let reopened = SavedCheck::parse(&bytes).unwrap();
            assert_eq!(
                reopened.hosts()[0].deltas().unwrap().root_free_inodes,
                Some(delta)
            );
            assert_eq!(reopened.outcome.label(), "Passed");
            assert_eq!(reopened.check(&limits).unwrap().outcome.label(), "Passed");
        }
    }

    #[test]
    fn root_availability_is_optional_and_excludes_reserved_space() {
        let legacy = document(vec![host("Web", "pilot@host:22")]);
        let old = parse(&legacy).unwrap();
        assert_eq!(serde_json::to_value(&old).unwrap(), legacy);
        assert!(old.hosts()[0].detail().contains("Root (/) unavailable"));
        let saved = with_root_space(2048);
        let measured = parse(&saved).unwrap();
        assert_eq!(serde_json::to_value(&measured).unwrap(), saved);
        assert!(
            measured.hosts()[0]
                .detail()
                .contains("Root (/) 2.0 KiB available (67% used)")
        );
        for (before, after) in [(&old, &measured), (&measured, &old)] {
            let diff = Comparison::new(before, after).unwrap();
            let row = serde_json::to_value(&diff.hosts()[0]).unwrap();
            assert_eq!(row["status"], "compared");
            assert!(row.get("root_available_delta_bytes").is_none());
        }
        let mut invalid = saved;
        invalid["hosts"][0]["reading"]["root_space"]["available_bytes"] = json!(u64::MAX);
        assert!(format!("{:#}", parse(&invalid).err().unwrap()).contains("root filesystem"));
    }

    #[test]
    fn root_availability_changes_round_trip_without_affecting_policy_results() {
        let before = parse(&with_root_space(2048)).unwrap();
        let full = parse(&with_root_space(0)).unwrap();
        for (baseline, current, delta, caption) in [
            (&before, &full, -2048, "−2.0 KiB"),
            (&full, &before, 2048, "+2.0 KiB"),
            (&full, &full, 0, "unchanged"),
        ] {
            let diff = Comparison::new(baseline, current).unwrap();
            let row = serde_json::to_value(&diff.hosts()[0]).unwrap();
            assert_eq!(row["root_available_delta_bytes"], delta);
            let mut markdown = Vec::new();
            diff.write_markdown(&mut markdown).unwrap();
            assert!(
                String::from_utf8(markdown)
                    .unwrap()
                    .contains(&format!("Root (/) available space {caption}"))
            );
            let check = diff
                .check(&Limits {
                    memory_used_increase_bytes: Some(0),
                    ..Limits::default()
                })
                .unwrap();
            let mut bytes = Vec::new();
            check.write(&mut bytes).unwrap();
            let reopened = SavedCheck::parse(&bytes).unwrap();
            assert_eq!(reopened.outcome.label(), "Passed");
            assert_eq!(reopened.hosts()[0].deltas().unwrap().root_free_inodes, None);
            assert_eq!(
                reopened.check(&reopened.limits()).unwrap().outcome.label(),
                "Passed"
            );
            assert_eq!(reopened.hosts()[0].detail(), diff.hosts()[0].detail());
        }
    }

    #[test]
    fn matches_normalized_ssh_endpoints_and_preserves_scope_differences() {
        let old = parse(&document(vec![
            host("Old title", "pilot@EXAMPLE.COM:22"),
            host("Old port", "pilot@host:2222"),
            host("Different account", "Pilot@case:22"),
            host("IPv6", "pilot@[2001:0db8::0001]:22"),
        ]))
        .unwrap();
        let mut renamed = host("New title", "pilot@example.com:22");
        renamed["pane_id"] = json!(42);
        renamed["reading"]["cpu_percent"] = Value::Null;
        renamed["reading"]["memory_used_bytes"] = json!(1024);
        renamed["reading"]["load_one_minute"] = json!(0.25);
        let new = parse(&document(vec![
            renamed,
            host("New port", "pilot@host:22"),
            host("New account", "pilot@case:22"),
            host("Same IPv6", "pilot@[2001:db8::1]:22"),
        ]))
        .unwrap();
        let comparison = Comparison::new(&old, &new).unwrap();
        let rows = comparison.hosts();
        assert_eq!(rows.len(), 6);
        assert!(rows[0].name.starts_with("New title"));
        assert_eq!(
            rows[0].detail(),
            "CPU unavailable · RAM −1.0 KiB used · 1 min load -0.25"
        );
        assert_eq!(rows[1].detail(), "Only in current check");
        assert_eq!(rows[2].detail(), "Only in current check");
        assert!(rows[3].detail().starts_with("CPU +0 pp"));
        assert_eq!(rows[4].detail(), "Only in baseline report");
        assert_eq!(rows[5].detail(), "Only in baseline report");
    }

    #[test]
    fn exceeded_addresses_use_current_spelling_and_exclude_passing_or_uncertain_hosts() {
        let baseline = parse(&document(vec![
            host("old", "ops@EAST:22"),
            host("pass", "ops@west:22"),
            host("ambiguous", "ops@south:22"),
        ]))
        .unwrap();
        let hot = |address| {
            let mut row = host("same title", address);
            row["reading"]["cpu_percent"] = json!(77);
            row
        };
        let current = parse(&document(vec![
            hot("ops@south:22"),
            host("same title", "ops@west:22"),
            hot("ops@east:22"),
            hot("ops@SOUTH:22"),
            hot("ops@new:22"),
        ]))
        .unwrap();
        let diff = Comparison::new(&baseline, &current).unwrap();
        let result = diff
            .check(&Limits {
                cpu_increase_hundredths_pp: Some(500),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(
            result.exceeded_endpoints().collect::<Vec<_>>(),
            ["ops@east:22"]
        );
    }

    #[test]
    fn duplicate_endpoints_do_not_select_an_arbitrary_reading() {
        let old = parse(&document(vec![host("One", "pilot@host:22")])).unwrap();
        let new = parse(&document(vec![
            host("First", "pilot@host:22"),
            host("Other pane", "pilot@HOST:22"),
        ]))
        .unwrap();
        let comparison = Comparison::new(&old, &new).unwrap();
        assert_eq!(comparison.hosts().len(), 1);
        assert_eq!(
            comparison.hosts()[0].detail(),
            "Ambiguous endpoint · 1 baseline entries · 2 current entries"
        );
    }

    #[test]
    fn rejects_unsupported_reports_and_inconsistent_measurements() {
        let mut saved = document(vec![host("One", "pilot@host:22")]);
        saved["schema_version"] = json!(2);
        assert!(format!("{:#}", parse(&saved).err().unwrap()).contains("Expected a version 1"));
        saved["schema_version"] = json!(1);
        saved["hosts"][0]["reading"]["memory_used_bytes"] = json!(8192);
        assert!(
            format!("{:#}", parse(&saved).err().unwrap()).contains("Invalid CPU, memory, or load")
        );
    }
}
