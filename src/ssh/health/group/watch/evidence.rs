use super::{Progress, Schedule};
use crate::ssh::health::{
    group::{
        comparison::{Check, Comparison, Limits, SavedCheck, baseline_digest},
        report::{Report, RolloutRoster, local_time, stamp},
        rollout_setup::NamedPolicy,
        validate_snapshot_timeout,
    },
    saved::{Outcome, read_bounded},
};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, FixedOffset};
use serde::{
    Deserialize, Serialize,
    ser::{Error as _, SerializeSeq},
};
use serde_json::value::RawValue;
use sha2::{Digest, Sha256};
use std::{
    io::{self, BufWriter, Write},
    num::NonZeroUsize,
    path::Path,
    sync::Arc,
};

pub mod comparison;
mod history;
mod journal;
pub(crate) use journal::JournalCapture;
pub use journal::{JournalSource, JournalSourceEvidence};
mod review;
pub use history::{ComparedHostHistory, HostHistory, HostHistoryComparison, HostHistoryRound};
pub use review::PolicyReview;

pub(in crate::ssh::health) const KIND: &str = "w11term-ssh-group-health-watch";
pub(in crate::ssh::health) const MAX_BYTES: u64 = 128 * 1024 * 1024;
const LEGACY_VERSION: u32 = 1;
const VERSION: u32 = 2;
const TOO_LARGE: &str = "SSH group Health watch evidence exceeds 128 MiB";

pub struct Plan<'a> {
    pub group: &'a str,
    pub policy: &'a str,
    pub baseline: &'a Report,
    pub limits: Limits,
    pub schedule: Schedule,
    pub timeout_seconds: u64,
    pub captured_at: DateTime<FixedOffset>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    InProgress,
    Finished,
    Canceled,
    Failed,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Self::InProgress => "Captured while running",
            Self::Finished => "Finished",
            Self::Canceled => "Canceled",
            Self::Failed => "Collection stopped",
        }
    }
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Summary {
    pub group: String,
    pub policy: String,
    pub samples_requested: u64,
    pub interval_seconds: u64,
    pub timeout_seconds: u64,
    pub status: Status,
    pub outcome: Outcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    captured_at: String,
    baseline: Check,
    baseline_sha256: String,
    limits: Limits,
}

impl Summary {
    fn same_schedule(&self, other: &Self) -> bool {
        self.samples_requested == other.samples_requested
            && self.interval_seconds == other.interval_seconds
    }

    pub fn baseline_caption(&self) -> String {
        self.baseline.caption("Baseline")
    }

    pub fn limits_caption(&self) -> String {
        self.limits.caption()
    }

    pub fn captured_caption(&self) -> String {
        local_time(&self.captured_at)
    }

    fn verify_baseline(&self, report: &Report) -> Result<()> {
        report.validate()?;
        ensure!(
            self.baseline.same_source(&Check::new(report)?)
                && self.baseline_sha256 == baseline_digest(report)?,
            "The baseline report does not match the watch baseline SHA-256 and metadata"
        );
        Ok(())
    }
}

#[derive(Clone)]
pub struct Evidence {
    pub summary: Summary,
    pub rounds: Vec<Arc<SavedCheck>>,
    baseline_report: Option<Arc<Report>>,
    document_sha256: String,
}

/// A validated watch and the original JSON needed to archive it without rereading a file.
pub struct WatchDocument {
    label: String,
    bytes: Vec<u8>,
    evidence: Evidence,
}

impl WatchDocument {
    pub fn load(path: &Path) -> Result<Self> {
        let label = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned();
        Self::from_data(label, read_bounded(path, MAX_BYTES, TOO_LARGE)?)
    }

    pub fn capture(
        label: String,
        plan: Plan<'_>,
        status: Status,
        error: Option<&str>,
        rounds: &[(&Comparison, Outcome)],
    ) -> Result<Self> {
        let mut bytes = Vec::new();
        write(plan, status, error, rounds, &mut bytes)?;
        Self::from_data(label, bytes)
    }

    fn from_data(label: String, bytes: Vec<u8>) -> Result<Self> {
        let evidence = Evidence::parse(&bytes)?;
        Ok(Self {
            label,
            bytes,
            evidence,
        })
    }

    pub fn evidence(&self) -> &Evidence {
        &self.evidence
    }

    pub fn write_json(&self, mut output: impl Write) -> io::Result<()> {
        output.write_all(&self.bytes)
    }
}

#[derive(Clone)]
pub struct RepeatPlan {
    pub baseline: Arc<Report>,
    pub policy: NamedPolicy,
    pub schedule: Schedule,
    pub timeout_seconds: u64,
    pub roster: Arc<RolloutRoster>,
}

#[derive(Deserialize, Serialize)]
struct Document<B, R> {
    kind: String,
    schema_version: u32,
    watch: Summary,
    #[serde(skip_serializing_if = "Option::is_none")]
    baseline_report: Option<B>,
    rounds: R,
}

impl Evidence {
    pub fn load(path: &Path) -> Result<Self> {
        Self::parse(&read_bounded(path, MAX_BYTES, TOO_LARGE)?)
    }

    pub fn baseline_report(&self) -> Option<&Arc<Report>> {
        self.baseline_report.as_ref()
    }

    pub fn verify_baseline_report(&self, report: &Report) -> Result<()> {
        self.summary.verify_baseline(report)
    }

    pub fn rollout_policy(&self) -> NamedPolicy {
        NamedPolicy {
            name: self.summary.policy.clone(),
            limits: self.summary.limits,
        }
    }

    /// Recover the original policy and schedule for the addresses measured by this watch.
    pub fn repeat_plan(&self, baseline: Arc<Report>) -> Result<RepeatPlan> {
        self.repeat_plan_with_policy(baseline, self.rollout_policy())
    }

    /// Use revised limits with the archived baseline, schedule, timeout and measured roster.
    pub fn repeat_plan_with_policy(
        &self,
        baseline: Arc<Report>,
        policy: NamedPolicy,
    ) -> Result<RepeatPlan> {
        if !self
            .baseline_report
            .as_ref()
            .is_some_and(|embedded| Arc::ptr_eq(embedded, &baseline))
        {
            self.verify_baseline_report(&baseline)?;
        }
        validate_snapshot_timeout(self.summary.timeout_seconds)?;
        Ok(RepeatPlan {
            policy: policy.validate()?,
            schedule: Schedule::new(
                self.summary.samples_requested,
                self.summary.interval_seconds,
            )?,
            timeout_seconds: self.summary.timeout_seconds,
            roster: Arc::new(self.repeat_roster(&baseline)?),
            baseline,
        })
    }

    fn repeat_roster(&self, baseline: &Report) -> Result<RolloutRoster> {
        match self.observed_roster()? {
            Some(roster) => Ok(roster),
            None => baseline.rollout_roster(),
        }
    }

    fn observed_roster(&self) -> Result<Option<RolloutRoster>> {
        let Some((first, later)) = self.rounds.split_first() else {
            return Ok(None);
        };
        let roster = first
            .current_roster()
            .context("Reading the roster from watch round 1")?;
        for (index, round) in later.iter().enumerate() {
            let number = index + 2;
            let actual = round
                .current_roster()
                .with_context(|| format!("Reading the roster from watch round {number}"))?;
            ensure!(
                actual == roster,
                "Watch round {number} used a different SSH roster"
            );
        }
        Ok(Some(roster))
    }

    fn parse(data: &[u8]) -> Result<Self> {
        Ok(Self::validated_document(data)?.0)
    }

    pub fn read_round(path: &Path, round: NonZeroUsize) -> Result<Box<RawValue>> {
        let data = read_bounded(path, MAX_BYTES, TOO_LARGE)?;
        let (_, raw_rounds) = Self::validated_document(&data)?;
        let value = raw_rounds.get(round.get() - 1).with_context(|| {
            format!(
                "Round {round} is unavailable. This watch has {} completed rounds",
                raw_rounds.len()
            )
        })?;
        Ok((*value).to_owned())
    }

    fn validated_document(data: &[u8]) -> Result<(Self, Vec<&RawValue>)> {
        let Document {
            kind,
            schema_version,
            mut watch,
            baseline_report,
            rounds: raw_rounds,
        } = serde_json::from_slice::<Document<Report, Vec<&RawValue>>>(data)
            .context("Invalid SSH group Health watch evidence")?;
        ensure!(
            kind == KIND && matches!(schema_version, LEGACY_VERSION | VERSION),
            "Expected version 1 or 2 SSH group Health watch evidence"
        );
        ensure!(
            baseline_report.is_some() == (schema_version == VERSION),
            "The archive's baseline report does not agree with its schema version"
        );
        let schedule = Schedule::new(watch.samples_requested, watch.interval_seconds)?;
        validate_snapshot_timeout(watch.timeout_seconds)?;
        watch.limits.validate()?;
        validate_status(watch.status, watch.error.as_deref())?;
        DateTime::parse_from_rfc3339(&watch.captured_at)
            .context("Invalid SSH group Health watch capture time")?;
        ensure!(
            watch.baseline_sha256.len() == 64
                && watch
                    .baseline_sha256
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit()),
            "Invalid baseline SHA-256 in SSH group Health watch evidence"
        );
        watch.baseline_sha256.make_ascii_lowercase();
        watch.baseline = watch.baseline.localize()?;
        if let Some(baseline_report) = &baseline_report {
            watch.verify_baseline(baseline_report)?;
        }
        ensure!(
            raw_rounds.len() as u64 <= schedule.samples(),
            "The archive contains more rounds than the watch requested"
        );
        let rounds = raw_rounds
            .iter()
            .enumerate()
            .map(|(index, round)| {
                let report = SavedCheck::parse(round.get().as_bytes())
                    .with_context(|| format!("Invalid Health watch round {}", index + 1))?;
                ensure!(
                    report.matches_watch(&watch.baseline, &watch.baseline_sha256, watch.limits),
                    "Health watch round {} uses different baseline evidence or limits",
                    index + 1
                );
                Ok(Arc::new(report))
            })
            .collect::<Result<Vec<_>>>()?;
        let outcome = watch_outcome(
            schedule,
            watch.status,
            rounds.iter().map(|round| round.outcome),
        )?;
        ensure!(
            outcome == watch.outcome,
            "The watch outcome does not agree with its rounds"
        );
        Ok((
            Self {
                summary: watch,
                rounds,
                baseline_report: baseline_report.map(Arc::new),
                // A comparison archive can move the JSON into a nested value.
                document_sha256: watch_json_sha256(data),
            },
            raw_rounds,
        ))
    }
}

fn watch_json_sha256(data: &[u8]) -> String {
    crate::sftp::digest_hex(Sha256::new_with_prefix(data.trim_ascii()))
}

pub fn write(
    plan: Plan<'_>,
    status: Status,
    error: Option<&str>,
    rounds: &[(&Comparison, Outcome)],
    output: impl Write,
) -> Result<()> {
    plan.limits.validate()?;
    validate_snapshot_timeout(plan.timeout_seconds)?;
    validate_status(status, error)?;
    let outcome = watch_outcome(
        plan.schedule,
        status,
        rounds.iter().map(|(_, outcome)| *outcome),
    )?;
    plan.baseline.validate()?;
    let baseline = Check::new(plan.baseline)?;
    let baseline_sha256 = baseline_digest(plan.baseline)?;
    ensure!(
        rounds
            .iter()
            .all(|(comparison, _)| comparison.matches_baseline(&baseline, &baseline_sha256)),
        "The watch rounds use different baseline evidence"
    );
    let document = Document {
        kind: KIND.into(),
        schema_version: VERSION,
        watch: Summary {
            group: plan.group.into(),
            policy: plan.policy.into(),
            samples_requested: plan.schedule.samples(),
            interval_seconds: plan.schedule.interval().as_secs(),
            timeout_seconds: plan.timeout_seconds,
            status,
            outcome,
            error: error.map(str::to_owned),
            captured_at: stamp(plan.captured_at),
            baseline,
            baseline_sha256,
            limits: plan.limits,
        },
        baseline_report: Some(plan.baseline),
        rounds: Rounds {
            checks: rounds,
            limits: plan.limits,
        },
    };
    let mut output = BufferedLimit {
        file: BufWriter::new(output),
        remaining: MAX_BYTES,
    };
    serde_json::to_writer_pretty(&mut output, &document)?;
    writeln!(output)?;
    output.flush()?;
    Ok(())
}

fn validate_status(status: Status, error: Option<&str>) -> Result<()> {
    ensure!(
        if status == Status::Failed {
            error.is_some_and(|message| !message.trim().is_empty())
        } else {
            error.is_none()
        },
        "Only a failed watch includes a collection error"
    );
    Ok(())
}

fn watch_outcome(
    schedule: Schedule,
    status: Status,
    outcomes: impl IntoIterator<Item = Outcome>,
) -> Result<Outcome> {
    let mut progress = Progress::new(schedule);
    let mut settled = false;
    for outcome in outcomes {
        ensure!(
            !settled,
            "The archive contains rounds after the watch settled"
        );
        settled = progress.record(outcome);
    }
    ensure!(
        settled == (status == Status::Finished),
        "The watch state does not agree with its completed rounds"
    );
    Ok(if settled {
        progress.outcome
    } else {
        Outcome::Inconclusive
    })
}

struct Rounds<'a> {
    checks: &'a [(&'a Comparison, Outcome)],
    limits: Limits,
}

impl Serialize for Rounds<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut sequence = serializer.serialize_seq(Some(self.checks.len()))?;
        for (comparison, outcome) in self.checks {
            let round = comparison.check(&self.limits).map_err(S::Error::custom)?;
            if round.outcome != *outcome {
                return Err(S::Error::custom(
                    "A watch round does not agree with its limits",
                ));
            }
            sequence.serialize_element(&round)?;
        }
        sequence.end()
    }
}

struct BufferedLimit<W: Write> {
    file: BufWriter<W>,
    remaining: u64,
}

impl<W: Write> Write for BufferedLimit<W> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        if buffer.len() as u64 > self.remaining {
            return Err(io::Error::other(TOO_LARGE));
        }
        let written = self.file.write(buffer)?;
        self.remaining -= written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::health::group::{
        Reading,
        report::{Host, Sort},
    };
    use serde_json::json;

    fn timestamp() -> DateTime<FixedOffset> {
        DateTime::parse_from_rfc3339("2026-11-01T01:30:00-07:00").unwrap()
    }

    fn report(group: &str, memory_used: u64) -> Report {
        let reading = Reading {
            cpu_percent: Some(20),
            memory_used,
            memory_total: u64::MAX,
            load_one_minute: 0.17000000000000004,
            sampled_at: timestamp(),
        };
        let host = Host::new(1, "East", None, "ops@east:22", Ok(&reading));
        Report::new(group, timestamp(), timestamp(), Sort::Roster, vec![host])
    }

    fn plan(baseline: &Report) -> Plan<'_> {
        Plan {
            group: "Rollout",
            policy: "Memory limit",
            baseline,
            limits: Limits {
                memory_used_increase_bytes: Some(1),
                load_increase_thousandths: Some(3),
                ..Default::default()
            },
            schedule: Schedule::new(4, 5).unwrap(),
            timeout_seconds: 30,
            captured_at: timestamp(),
        }
    }

    #[test]
    fn journal_source_verifies_the_completed_round_and_authenticated_endpoint() -> Result<()> {
        use crate::ssh::health::log_snapshot::WatchRound;

        let baseline = report("Baseline fleet", 0);
        let pass = Comparison::new(&baseline, &report("First round", 1))?;
        let breach = Comparison::new(&baseline, &report("Second round", u64::MAX))?;
        let document = WatchDocument::capture(
            "original.json".into(),
            plan(&baseline),
            Status::Finished,
            None,
            &[(&pass, Outcome::Passed), (&breach, Outcome::Exceeded)],
        )?;
        let provenance = document.journal_provenance(2).unwrap();
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("renamed.json");
        let mut bytes = b" \r\n".to_vec();
        document.write_json(&mut bytes)?;
        std::fs::write(&path, bytes)?;
        let source = WatchDocument::open_journal_source(&path, &provenance, "ops@EAST:22")?;
        assert_eq!((source.round_index, source.host_index), (1, 0));
        assert!(!source.from_comparison);
        assert!(WatchDocument::open_journal_source(&path, &provenance, "root@east:22").is_err());

        let mut missing_round = provenance.clone();
        missing_round.round = NonZeroUsize::new(3).unwrap();
        assert!(WatchDocument::open_journal_source(&path, &missing_round, "ops@east:22").is_err());
        let wrong_time = WatchRound::new(
            &provenance.watch_name,
            &provenance.watch_sha256,
            provenance.round,
            provenance.completion()? + chrono::TimeDelta::seconds(1),
        );
        assert!(WatchDocument::open_journal_source(&path, &wrong_time, "ops@east:22").is_err());
        Ok(())
    }

    #[test]
    fn watch_evidence_round_trips_a_late_breach_and_the_original_exact_verdicts() {
        let baseline = report("Baseline fleet", 0);
        let pass = Comparison::new(&baseline, &report("First round", 1)).unwrap();
        let breach = Comparison::new(&baseline, &report("Second round", u64::MAX)).unwrap();
        let rounds = [(&pass, Outcome::Passed), (&breach, Outcome::Exceeded)];
        let mut bytes = Vec::new();
        write(plan(&baseline), Status::Finished, None, &rounds, &mut bytes).unwrap();

        let evidence = Evidence::parse(&bytes).unwrap();
        let restored = evidence.baseline_report().unwrap();
        assert_eq!(
            baseline_digest(restored).unwrap(),
            baseline_digest(&baseline).unwrap()
        );
        let wire: serde_json::Value =
            serde_json::from_slice(&serde_json::to_vec(restored.as_ref()).unwrap()).unwrap();
        let from_control = Report::from_document(wire).unwrap();
        assert_eq!(
            baseline_digest(&from_control).unwrap(),
            baseline_digest(&baseline).unwrap()
        );
        assert_eq!(evidence.summary.policy, "Memory limit");
        assert_eq!(evidence.summary.samples_requested, 4);
        assert_eq!(evidence.summary.status, Status::Finished);
        assert!(evidence.summary.outcome == Outcome::Exceeded);
        assert!(evidence.rounds[0].outcome == Outcome::Passed);
        assert!(evidence.rounds[1].outcome == Outcome::Exceeded);
        assert!(
            evidence.rounds[1]
                .current_caption()
                .contains("Second round")
        );
        assert_eq!(evidence.rounds.len(), 2);
    }

    #[test]
    fn partial_evidence_keeps_completed_rounds_and_failed_evidence_keeps_the_error() {
        let baseline = report("Baseline fleet", 0);
        let pass = Comparison::new(&baseline, &report("First round", 1)).unwrap();
        for status in [Status::InProgress, Status::Canceled, Status::Failed] {
            let rounds = [(&pass, Outcome::Passed)];
            let error = (status == Status::Failed).then_some("SSH roster changed");
            let mut bytes = Vec::new();
            write(plan(&baseline), status, error, &rounds, &mut bytes).unwrap();
            let evidence = Evidence::parse(&bytes).unwrap();
            assert_eq!(evidence.summary.status, status);
            assert!(evidence.summary.outcome == Outcome::Inconclusive);
            assert!(evidence.rounds[0].outcome == Outcome::Passed);
            assert_eq!(evidence.summary.error.as_deref(), error);
        }
        let mut bytes = Vec::new();
        write(
            plan(&baseline),
            Status::Failed,
            Some("No connection"),
            &[],
            &mut bytes,
        )
        .unwrap();
        let evidence = Evidence::parse(&bytes).unwrap();
        assert!(evidence.rounds.is_empty());
        assert!(evidence.baseline_report().is_some());
    }

    #[test]
    fn validates_embedded_baseline_and_reads_legacy_watch_metadata() {
        let baseline = report("Baseline fleet", 0);
        let pass = Comparison::new(&baseline, &report("First round", 1)).unwrap();
        let mut bytes = Vec::new();
        write(
            plan(&baseline),
            Status::Canceled,
            None,
            &[(&pass, Outcome::Passed)],
            &mut bytes,
        )
        .unwrap();
        let mut document: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(document["schema_version"], VERSION);
        document["baseline_report"]["hosts"][0]["reading"]["memory_used_bytes"] = json!(1);
        let altered = serde_json::to_vec(&document).unwrap();
        let error = Evidence::parse(&altered).err().unwrap().to_string();
        assert!(error.contains("does not match the watch baseline SHA-256"));

        document.as_object_mut().unwrap().remove("baseline_report");
        let missing = serde_json::to_vec(&document).unwrap();
        assert!(Evidence::parse(&missing).is_err());
        document["schema_version"] = json!(LEGACY_VERSION);
        let legacy = Evidence::parse(&serde_json::to_vec(&document).unwrap()).unwrap();
        assert!(legacy.baseline_report().is_none());
        assert_eq!(legacy.rounds.len(), 1);
        assert!(legacy.rounds[0].outcome == Outcome::Passed);
        legacy.verify_baseline_report(&baseline).unwrap();
        assert!(
            legacy
                .verify_baseline_report(&report("Baseline fleet", 5))
                .is_err()
        );
    }

    #[test]
    fn repeats_the_observed_roster_and_checks_all_completed_rounds() {
        let baseline = report("Baseline fleet", 0);
        let west = || Host::new(2, "West", None, "ops@west:22", Err("no reading"));
        let current = Report::new(
            "Rollout",
            timestamp(),
            timestamp(),
            Sort::Roster,
            vec![west()],
        );
        let west_round = Comparison::new(&baseline, &current).unwrap();
        let east_round = Comparison::new(&baseline, &baseline).unwrap();
        let evidence = |rounds: &[(&Comparison, Outcome)]| {
            let mut bytes = Vec::new();
            write(plan(&baseline), Status::Canceled, None, rounds, &mut bytes).unwrap();
            Evidence::parse(&bytes).unwrap()
        };

        let west_evidence = evidence(&[(&west_round, Outcome::Inconclusive)]);
        let repeat = west_evidence
            .repeat_plan(west_evidence.baseline_report().unwrap().clone())
            .unwrap();
        assert_eq!(
            repeat.roster.digest().unwrap(),
            current.rollout_roster_digest().unwrap()
        );
        assert_eq!(repeat.policy.name, "Memory limit");
        assert_eq!(repeat.policy.limits.memory_used_increase_bytes, Some(1));
        assert_eq!(repeat.schedule.samples(), 4);
        assert_eq!(repeat.schedule.interval().as_secs(), 5);
        assert_eq!(repeat.timeout_seconds, 30);
        let empty = evidence(&[]);
        assert_eq!(
            empty.repeat_roster(&baseline).unwrap().digest().unwrap(),
            baseline.rollout_roster_digest().unwrap()
        );
        let changed = evidence(&[
            (&west_round, Outcome::Inconclusive),
            (&east_round, Outcome::Passed),
        ]);
        assert!(
            changed
                .repeat_roster(&baseline)
                .err()
                .unwrap()
                .to_string()
                .contains("round 2")
        );

        let duplicate = Report::new(
            "Rollout",
            timestamp(),
            timestamp(),
            Sort::Roster,
            vec![
                west(),
                Host::new(3, "West again", None, "ops@west:22", Err("no reading")),
            ],
        );
        let ambiguous = Comparison::new(&baseline, &duplicate).unwrap();
        let error = evidence(&[(&ambiguous, Outcome::Inconclusive)])
            .repeat_roster(&baseline)
            .err()
            .unwrap();
        assert!(format!("{error:#}").contains("more than one pane for ops@west:22"));
    }

    #[test]
    fn rejects_mixed_evidence_and_samples_recorded_after_a_breach() {
        let baseline = report("Baseline fleet", 0);
        let different = report("Baseline fleet", 15);
        let breach = Comparison::new(&baseline, &report("Round", 10)).unwrap();
        let pass = Comparison::new(&baseline, &report("Round", 1)).unwrap();
        let mut document = Vec::new();
        assert!(
            write(
                plan(&different),
                Status::Finished,
                None,
                &[(&breach, Outcome::Exceeded)],
                &mut document
            )
            .is_err()
        );
        assert!(
            write(
                plan(&baseline),
                Status::Finished,
                None,
                &[(&breach, Outcome::Exceeded), (&pass, Outcome::Passed)],
                &mut document
            )
            .is_err()
        );
        assert!(
            write(
                plan(&baseline),
                Status::Finished,
                None,
                &[(&pass, Outcome::Passed)],
                &mut document
            )
            .is_err()
        );
        write(
            plan(&baseline),
            Status::Finished,
            None,
            &[(&breach, Outcome::Exceeded)],
            &mut document,
        )
        .unwrap();
        let value: serde_json::Value = serde_json::from_slice(&document).unwrap();
        for (key, invalid, expected) in [
            (
                "limits",
                json!({"memory_used_increase_bytes": 15}),
                "different baseline evidence or limits",
            ),
            (
                "baseline_sha256",
                json!("0".repeat(64)),
                "does not match the watch baseline SHA-256",
            ),
            ("outcome", json!("passed"), "outcome does not agree"),
        ] {
            let mut tampered = value.clone();
            tampered["watch"][key] = invalid;
            let error = Evidence::parse(&serde_json::to_vec(&tampered).unwrap())
                .err()
                .unwrap();
            assert!(format!("{error:#}").contains(expected), "{error:#}");
        }
    }
}
