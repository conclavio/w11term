use super::super::HostDeltas;
use super::{
    CHECK_KIND, CHECK_VERSION, Check, CheckReport, Checks, Evaluation, HostChange, HostReview,
    Limits,
};
use super::{Change, Outcome, combine};
use crate::{
    diagnostic_text::{bytes, safe_text},
    ssh::{
        Endpoint,
        health::{group::report::RolloutRoster, saved::read_bounded},
    },
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Deserializer, Serialize, de};
use serde_json::value::RawValue;
use std::{collections::BTreeSet, path::Path};

mod comparison;
pub use comparison::{BaselineMatch, VerdictChange, VerdictComparison};

// Pretty-printed checks include two reports' distinct endpoints and up to five
// evaluations per endpoint. Their JSON can be much larger than either source.
pub(in crate::ssh::health) const CHECK_MAX_BYTES: u64 = 128 * 1024 * 1024;

pub struct SavedCheck {
    baseline: Check,
    current: Check,
    baseline_sha256: Option<String>,
    limits: Limits,
    pub outcome: Outcome,
    hosts: Vec<SavedHostReview>,
}

#[derive(Clone, Serialize)]
pub struct SavedHostReview {
    #[serde(flatten)]
    host: HostChange,
    pub outcome: Outcome,
    checks: Checks,
}

#[derive(Deserialize)]
struct Document {
    kind: String,
    schema_version: u32,
    baseline: Check,
    current: Check,
    baseline_sha256: Option<String>,
    limits: Limits,
    outcome: Outcome,
    hosts: Vec<StoredHost>,
}

// Read the flattened wire fields directly so signed deltas outside the i64
// range stay integers through deserialization.
#[derive(Deserialize)]
struct StoredHost {
    name: String,
    endpoint: String,
    status: Status,
    cpu_delta_percent_points: Option<i16>,
    memory_used_delta_bytes: Option<i128>,
    load_one_minute_delta: Option<ExactFloat>,
    root_available_delta_bytes: Option<i128>,
    root_free_delta_inodes: Option<i128>,
    uptime_delta_seconds: Option<i128>,
    baseline_error: Option<String>,
    current_error: Option<String>,
    baseline_entries: Option<usize>,
    current_entries: Option<usize>,
    outcome: Outcome,
    checks: StoredChecks,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    Compared,
    ReadingUnavailable,
    OnlyInCurrent,
    OnlyInBaseline,
    AmbiguousEndpoint,
}

#[derive(Deserialize)]
struct StoredChecks {
    cpu_increase_percentage_points: Option<Evaluation<ExactFloat>>,
    memory_used_increase_bytes: Option<Evaluation<u64>>,
    load_one_minute_increase: Option<Evaluation<ExactFloat>>,
    root_available_drop_bytes: Option<Evaluation<u64>>,
    root_free_drop_inodes: Option<Evaluation<u64>>,
}

#[derive(Clone, Copy, PartialEq, PartialOrd)]
struct ExactFloat(f64);

impl<'de> Deserialize<'de> for ExactFloat {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        // Policy checks round load changes at thousandth boundaries. Recover
        // the exact float the report writer serialized before checking it.
        let token = <&RawValue>::deserialize(deserializer)?;
        let value = token.get().parse::<f64>().map_err(de::Error::custom)?;
        if !value.is_finite() {
            return Err(de::Error::custom("Expected a finite Health measurement"));
        }
        Ok(Self(value))
    }
}

impl SavedCheck {
    pub fn load(path: &Path) -> Result<Self> {
        let data = read_bounded(
            path,
            CHECK_MAX_BYTES,
            "SSH group Health check report exceeds 128 MiB",
        )?;
        Self::parse(&data)
    }

    pub(in crate::ssh::health::group) fn parse(data: &[u8]) -> Result<Self> {
        let document: Document =
            serde_json::from_slice(data).context("Invalid SSH group Health check report")?;
        ensure!(
            document.kind == CHECK_KIND
                && document.schema_version == CHECK_VERSION
                && !document.hosts.is_empty(),
            "Expected a version 1 SSH group Health check report with at least one host"
        );
        let limits = document.limits;
        limits.validate()?;
        let baseline_sha256 = document
            .baseline_sha256
            .map(|digest| {
                ensure!(
                    digest.len() == 64 && digest.bytes().all(|byte| byte.is_ascii_hexdigit()),
                    "Invalid baseline SHA-256 in group Health check"
                );
                Ok(digest.to_ascii_lowercase())
            })
            .transpose()?;
        let mut endpoints = BTreeSet::new();
        let mut outcome = Outcome::Passed;
        let mut hosts = Vec::with_capacity(document.hosts.len());
        for stored in document.hosts {
            let endpoint = Endpoint::from_display(&stored.endpoint)
                .context("Invalid SSH endpoint in check")?;
            ensure!(endpoints.insert(endpoint), "Repeated SSH endpoint in check");
            let host = stored.validate(&limits)?;
            outcome = combine(outcome, host.outcome);
            hosts.push(host);
        }
        ensure!(
            outcome == document.outcome,
            "The overall outcome does not agree with the host results"
        );
        Ok(Self {
            baseline: document.baseline.localize()?,
            current: document.current.localize()?,
            baseline_sha256,
            limits,
            outcome,
            hosts,
        })
    }

    pub fn baseline_caption(&self) -> String {
        self.baseline.caption("Baseline")
    }

    pub fn current_caption(&self) -> String {
        self.current.caption("Current")
    }

    pub fn current_completed_at(&self) -> &str {
        &self.current.completed_at
    }

    pub fn limits_caption(&self) -> String {
        self.limits.caption()
    }

    pub(in crate::ssh::health::group) fn limits(&self) -> Limits {
        self.limits
    }

    pub(in crate::ssh::health::group) fn matches_watch(
        &self,
        baseline: &Check,
        digest: &str,
        limits: Limits,
    ) -> bool {
        self.baseline.same_source(baseline)
            && self.baseline_sha256.as_deref() == Some(digest)
            && self.limits == limits
    }

    pub fn hosts(&self) -> &[SavedHostReview] {
        &self.hosts
    }

    pub(in crate::ssh::health::group) fn check(&self, limits: &Limits) -> Result<CheckReport<'_>> {
        CheckReport::new(
            &self.baseline,
            &self.current,
            self.baseline_sha256.as_deref(),
            self.hosts.iter().map(|review| &review.host),
            limits,
        )
    }

    pub(in crate::ssh::health::group) fn current_roster(&self) -> Result<RolloutRoster> {
        let mut current = Vec::with_capacity(self.hosts.len());
        for row in &self.hosts {
            match row.host.outcome {
                Change::OnlyInBaseline { .. }
                | Change::AmbiguousEndpoint {
                    current_entries: 0, ..
                } => continue,
                Change::AmbiguousEndpoint {
                    current_entries, ..
                } => ensure!(
                    current_entries == 1,
                    "The archived watch used more than one pane for {}",
                    safe_text(&row.host.endpoint)
                ),
                _ => {}
            }
            current.push(row.host.endpoint.as_str());
        }
        ensure!(
            !current.is_empty(),
            "The completed watch round is missing its SSH roster"
        );
        RolloutRoster::from_addresses(current)
    }
}

impl CheckReport<'_> {
    pub(in crate::ssh::health::group) fn into_saved(self) -> SavedCheck {
        SavedCheck {
            baseline: self.baseline.clone(),
            current: self.current.clone(),
            baseline_sha256: self.baseline_sha256.map(str::to_owned),
            limits: self.limits,
            outcome: self.outcome,
            hosts: self
                .hosts
                .into_iter()
                .map(|review| SavedHostReview {
                    host: review.host.clone(),
                    outcome: review.outcome,
                    checks: review.checks,
                })
                .collect(),
        }
    }
}

impl Limits {
    pub(in crate::ssh::health::group) fn caption(self) -> String {
        [
            self.cpu_increase_hundredths_pp
                .map(|value| format!("CPU {:.2} pp", f64::from(value) / 100.0)),
            self.memory_used_increase_bytes
                .map(|value| format!("RAM used {}", bytes(value))),
            self.load_increase_thousandths
                .map(|value| format!("1 min load {:.3}", value as f64 / 1000.0)),
            self.root_available_drop_bytes
                .map(|value| format!("Root (/) space drop {}", bytes(value))),
            self.root_free_drop_inodes
                .map(|value| format!("Root (/) inode drop {value}")),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
    }
}

impl SavedHostReview {
    pub fn endpoint(&self) -> &str {
        &self.host.endpoint
    }

    pub fn matches_current_endpoint(&self, endpoint: &str) -> bool {
        match self.host.outcome {
            Change::OnlyInBaseline { .. } => false,
            Change::AmbiguousEndpoint {
                current_entries, ..
            } if current_entries != 1 => false,
            _ => Endpoint::from_display(endpoint)
                .is_some_and(|key| Endpoint::from_display(self.endpoint()).as_ref() == Some(&key)),
        }
    }

    pub(in crate::ssh::health::group) fn recheck(&self, limits: &Limits) -> Self {
        let review = HostReview::new(&self.host, limits);
        Self {
            host: self.host.clone(),
            outcome: review.outcome,
            checks: review.checks,
        }
    }

    pub fn deltas(&self) -> Option<HostDeltas> {
        let Change::Compared {
            cpu_delta_percent_points,
            memory_used_delta_bytes,
            load_one_minute_delta,
            root_available_delta_bytes,
            root_free_delta_inodes,
            ..
        } = self.host.outcome
        else {
            return None;
        };
        Some(HostDeltas {
            cpu_percent_points: cpu_delta_percent_points,
            memory_used_bytes: memory_used_delta_bytes,
            load_one_minute: load_one_minute_delta,
            root_available_bytes: root_available_delta_bytes,
            root_free_inodes: root_free_delta_inodes,
        })
    }

    pub(in crate::ssh::health::group) fn identity(&self) -> (&str, &str) {
        (&self.host.name, &self.host.endpoint)
    }

    pub(in crate::ssh::health::group) fn checks(&self) -> &Checks {
        &self.checks
    }

    pub fn title(&self) -> String {
        self.host.title()
    }

    pub fn detail(&self) -> String {
        self.host.detail()
    }

    pub fn checks_caption(&self) -> String {
        self.checks.caption()
    }
}

impl StoredHost {
    fn validate(self, limits: &Limits) -> Result<SavedHostReview> {
        let StoredHost {
            name,
            endpoint,
            status,
            cpu_delta_percent_points,
            memory_used_delta_bytes,
            load_one_minute_delta,
            root_available_delta_bytes,
            root_free_delta_inodes,
            uptime_delta_seconds,
            baseline_error,
            current_error,
            baseline_entries,
            current_entries,
            outcome,
            checks,
        } = self;
        ensure!(
            root_available_delta_bytes.is_none_or(|n| {
                matches!(status, Status::Compared) && n.unsigned_abs() <= u128::from(u64::MAX)
            }),
            "Invalid root filesystem change"
        );
        ensure!(
            root_free_delta_inodes.is_none_or(|n| {
                // u64::MAX represents an unknown inode total, never a measured count.
                matches!(status, Status::Compared) && n.unsigned_abs() < u128::from(u64::MAX)
            }),
            "Invalid root inode change"
        );
        ensure!(
            uptime_delta_seconds.is_none_or(|n| {
                matches!(status, Status::Compared) && n.unsigned_abs() <= u128::from(u64::MAX)
            }),
            "Invalid uptime change"
        );
        let change = match status {
            Status::Compared => {
                let memory_used_delta_bytes =
                    memory_used_delta_bytes.context("A matched host is missing its RAM change")?;
                let load_one_minute_delta = load_one_minute_delta
                    .context("A matched host is missing its load change")?
                    .0;
                ensure!(
                    cpu_delta_percent_points.is_none_or(|n| (-100..=100).contains(&n))
                        && memory_used_delta_bytes.unsigned_abs() <= u128::from(u64::MAX),
                    "Invalid metric change for a matched host"
                );
                Change::Compared {
                    cpu_delta_percent_points,
                    memory_used_delta_bytes,
                    load_one_minute_delta,
                    root_available_delta_bytes,
                    root_free_delta_inodes,
                    uptime_delta_seconds,
                }
            }
            Status::ReadingUnavailable => {
                ensure!(
                    baseline_error.is_some() || current_error.is_some(),
                    "A host with an unavailable reading is missing its error"
                );
                Change::ReadingUnavailable {
                    baseline_error,
                    current_error,
                }
            }
            Status::OnlyInCurrent => Change::OnlyInCurrent { current_error },
            Status::OnlyInBaseline => Change::OnlyInBaseline { baseline_error },
            Status::AmbiguousEndpoint => {
                let (Some(baseline_entries), Some(current_entries)) =
                    (baseline_entries, current_entries)
                else {
                    anyhow::bail!("An ambiguous endpoint is missing its entry counts");
                };
                ensure!(
                    baseline_entries > 1 || current_entries > 1,
                    "Invalid ambiguous endpoint counts"
                );
                Change::AmbiguousEndpoint {
                    baseline_entries,
                    current_entries,
                }
            }
        };
        let host = HostChange {
            name,
            endpoint,
            outcome: change,
        };
        let expected = HostReview::new(&host, limits);
        let stored = Checks {
            cpu_increase_percentage_points: checks
                .cpu_increase_percentage_points
                .map(|value| value.map(|n| n.0)),
            memory_used_increase_bytes: checks.memory_used_increase_bytes,
            root_available_drop_bytes: checks.root_available_drop_bytes,
            root_free_drop_inodes: checks.root_free_drop_inodes,
            load_one_minute_increase: checks
                .load_one_minute_increase
                .map(|value| value.map(|n| n.0)),
        };
        ensure!(
            expected.outcome == outcome && expected.checks == stored,
            "The policy result does not agree with the measurements and limits"
        );
        Ok(SavedHostReview {
            host,
            outcome,
            checks: stored,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::health::group::{
        Reading,
        comparison::Comparison,
        report::{Host, Report, Sort},
    };
    use chrono::DateTime;

    fn report(name: &str, samples: [(u64, f64); 2]) -> Report {
        let sampled_at = DateTime::parse_from_rfc3339("2026-04-15T19:00:00.000+00:00").unwrap();
        let hosts = ["ops@rise:22", "ops@fall:22"]
            .into_iter()
            .zip(samples)
            .enumerate()
            .map(|(i, (endpoint, (memory_used, load_one_minute)))| {
                Host::new(
                    i as u64,
                    endpoint,
                    None,
                    endpoint,
                    Ok(&Reading {
                        cpu_percent: Some(15),
                        memory_used,
                        memory_total: u64::MAX,
                        load_one_minute,
                        root_space: None,
                        root_inodes: None,
                        uptime_seconds: 12,
                        sampled_at,
                    }),
                )
            })
            .collect();
        Report::new(name, sampled_at, sampled_at, Sort::Roster, hosts)
    }

    fn export() -> String {
        let comparison = Comparison::new(
            &report("Before", [(0, 0.0), (u64::MAX, 1.0)]),
            &report("After", [(u64::MAX, 0.1005), (0, 0.0)]),
        )
        .unwrap();
        let mut bytes = Vec::new();
        comparison
            .check(&Limits {
                cpu_increase_hundredths_pp: Some(1000),
                memory_used_increase_bytes: Some(u64::MAX - 1),
                root_available_drop_bytes: None,
                root_free_drop_inodes: None,
                load_increase_thousandths: Some(100),
            })
            .unwrap()
            .write(&mut bytes)
            .unwrap();
        String::from_utf8(bytes).unwrap()
    }

    #[test]
    fn reopens_writer_output_with_exact_large_deltas() {
        let document = export();
        assert!(document.contains("-18446744073709551615"));
        let report = SavedCheck::parse(document.as_bytes()).unwrap();
        assert_eq!(report.outcome.label(), "Exceeded");
        assert_eq!(report.hosts()[0].outcome.label(), "Exceeded");
        assert_eq!(report.hosts()[1].outcome.label(), "Passed");
        assert!(report.hosts()[0].checks_caption().contains("limit 0.100"));
    }

    #[test]
    fn rejects_impossible_root_deltas_in_saved_checks() {
        let document = export().replacen(
            "\"status\": \"compared\"",
            "\"status\": \"compared\", \"root_available_delta_bytes\": -18446744073709551616",
            1,
        );
        assert!(
            SavedCheck::parse(document.as_bytes())
                .err()
                .unwrap()
                .to_string()
                .contains("root filesystem")
        );
    }

    #[test]
    fn saved_uptime_changes_require_two_possible_clock_readings() {
        let source = export();
        for seconds in ["-18446744073709551616", "18446744073709551616"] {
            let value = source.replacen(
                "\"uptime_delta_seconds\": 0",
                &format!("\"uptime_delta_seconds\": {seconds}"),
                1,
            );
            assert!(
                SavedCheck::parse(value.as_bytes())
                    .err()
                    .unwrap()
                    .to_string()
                    .contains("uptime")
            );
        }
        let unmatched = source.replacen(
            "\"status\": \"compared\"",
            "\"status\": \"only_in_current\"",
            1,
        );
        assert!(
            SavedCheck::parse(unmatched.as_bytes())
                .err()
                .unwrap()
                .to_string()
                .contains("uptime")
        );
    }

    #[test]
    fn saved_root_inode_changes_require_two_plausible_readings() {
        for (status, delta) in [
            ("compared", "-18446744073709551615"),
            ("compared", "18446744073709551616"),
            ("only_in_current", "1"),
        ] {
            let document = export().replacen(
                "\"status\": \"compared\"",
                &format!("\"status\": \"{status}\", \"root_free_delta_inodes\": {delta}"),
                1,
            );
            assert!(
                SavedCheck::parse(document.as_bytes())
                    .err()
                    .unwrap()
                    .to_string()
                    .contains("root inode")
            );
        }
    }

    #[test]
    fn matches_only_the_current_account_host_and_port() {
        let mut report = SavedCheck::parse(export().as_bytes()).unwrap();
        let host = &mut report.hosts[0];
        host.host.endpoint = "ops@[2001:db8::1]:2222".into();
        assert!(host.matches_current_endpoint("ops@[2001:0DB8:0:0::1]:2222"));
        assert!(!host.matches_current_endpoint("Ops@[2001:db8::1]:2222"));
        assert!(!host.matches_current_endpoint("ops@[2001:db8::1]:22"));
        host.host.outcome = Change::OnlyInBaseline {
            baseline_error: None,
        };
        assert!(!host.matches_current_endpoint("ops@[2001:db8::1]:2222"));
        host.host.outcome = Change::AmbiguousEndpoint {
            baseline_entries: 1,
            current_entries: 2,
        };
        assert!(!host.matches_current_endpoint("ops@[2001:db8::1]:2222"));
    }

    #[test]
    fn rejects_changed_verdicts_and_thresholds() {
        let document = export();
        let changed_total =
            document.replacen("\"outcome\": \"exceeded\"", "\"outcome\": \"passed\"", 1);
        let changed_host_limit = document.replacen("\"maximum\": 10.0", "\"maximum\": 11.0", 1);
        for (changed, reason) in [
            (changed_total, "overall outcome"),
            (changed_host_limit, "measurements and limits"),
        ] {
            assert!(
                SavedCheck::parse(changed.as_bytes())
                    .err()
                    .unwrap()
                    .to_string()
                    .contains(reason)
            );
        }
    }
}
