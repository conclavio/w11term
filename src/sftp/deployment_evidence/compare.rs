use super::*;
use std::{collections::BTreeMap, io::Write};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Match {
    Same,
    Different,
    Unknown,
}

impl Match {
    fn label(self) -> &'static str {
        match self {
            Self::Same => "Same",
            Self::Different => "Different",
            Self::Unknown => "Unknown",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Change {
    Unchanged,
    Changed,
    Regressed,
    Recovered,
    Inconclusive,
    DifferentInputs,
    UnverifiedInputs,
    OnlyBefore,
    OnlyAfter,
    Ambiguous,
}

impl Change {
    fn label(self) -> &'static str {
        match self {
            Self::Unchanged => "Unchanged",
            Self::Changed => "Changed",
            Self::Regressed => "Regressed",
            Self::Recovered => "Recovered",
            Self::Inconclusive => "Inconclusive",
            Self::DifferentInputs => "Different inputs",
            Self::UnverifiedInputs => "Unverified inputs",
            Self::OnlyBefore => "Only before",
            Self::OnlyAfter => "Only after",
            Self::Ambiguous => "Ambiguous",
        }
    }
}

#[derive(Serialize)]
struct Run {
    completed_unix_seconds: u64,
    status: Status,
    reference: Reference,
    policy: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    roster: Option<String>,
}

impl From<&DeploymentEvidence> for Run {
    fn from(evidence: &DeploymentEvidence) -> Self {
        Self {
            completed_unix_seconds: evidence.completed_unix_seconds,
            status: evidence.status,
            reference: evidence.reference.clone(),
            policy: evidence.policy.clone(),
            roster: evidence.roster.clone(),
        }
    }
}

#[derive(Serialize)]
struct Observation {
    pane: NonZeroU64,
    path: String,
    status: Option<Status>,
    changed_path_count: Option<usize>,
    report_verified: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

impl From<&Target> for Observation {
    fn from(target: &Target) -> Self {
        Self {
            pane: target.pane,
            path: target.path.clone(),
            status: target.check.as_ref().map(|check| check.status),
            changed_path_count: target.check.as_ref().map(|check| check.changed_path_count),
            report_verified: target.has_report(),
            error: target.error.clone(),
        }
    }
}

#[derive(Serialize)]
struct Row {
    ssh_destination: String,
    path: String,
    change: Change,
    before: Vec<Observation>,
    after: Vec<Observation>,
}

#[derive(Default, Serialize)]
struct Unidentified {
    before: Vec<Observation>,
    after: Vec<Observation>,
}

#[derive(Serialize)]
pub struct Comparison {
    format: &'static str,
    schema_version: u8,
    baseline_match: Match,
    policy_match: Match,
    before: Run,
    after: Run,
    rows: Vec<Row>,
    unidentified: Unidentified,
}

type PairedTargets<'a> = [Vec<&'a Target>; 2];

struct VerifiedRun {
    evidence: DeploymentEvidence,
    criteria: Option<Criteria>,
    check_fingerprints: BTreeMap<NonZeroU64, String>,
}

impl VerifiedRun {
    fn open(path: &Path) -> Result<Self> {
        let mut bundle = SavedBundle::open(path)?;
        let mut check_fingerprints = BTreeMap::new();
        let criteria = bundle.verify_all_with(None, |target, report| {
            let policy = report
                .deployment_policy
                .as_ref()
                .context("Missing verified deployment policy")?;
            let outcome = evaluate(report, &policy.criteria);
            check_fingerprints.insert(target.pane, digest(&serde_json::to_vec(&outcome)?));
            Ok(())
        })?;
        Ok(Self {
            evidence: bundle.evidence,
            criteria,
            check_fingerprints,
        })
    }
}

impl Comparison {
    pub fn open(before: &Path, after: &Path, changes_only: bool) -> Result<Self> {
        let before = VerifiedRun::open(before).context("Opening the before deployment run")?;
        let after = VerifiedRun::open(after).context("Opening the after deployment run")?;
        Ok(Self::build(&before, &after, changes_only))
    }

    fn build(before: &VerifiedRun, after: &VerifiedRun, changes_only: bool) -> Self {
        let baseline_match = match_baseline(&before.evidence.reference, &after.evidence.reference);
        let policy_match = match before.criteria.as_ref().zip(after.criteria.as_ref()) {
            Some((before, after)) if before == after => Match::Same,
            Some(_) => Match::Different,
            None => Match::Unknown,
        };
        let mut targets = BTreeMap::<(&str, &str), PairedTargets<'_>>::new();
        let mut unidentified = Unidentified::default();
        for (side, run) in [before, after].into_iter().enumerate() {
            for target in &run.evidence.targets {
                if let Some(destination) = target.ssh_destination.as_deref() {
                    targets.entry((destination, &target.path)).or_default()[side].push(target);
                } else if side == 0 {
                    unidentified.before.push(target.into());
                } else {
                    unidentified.after.push(target.into());
                }
            }
        }
        let rows = targets
            .into_iter()
            .filter_map(|((destination, path), [left, right])| {
                let inputs = (baseline_match, policy_match);
                let fingerprints = (
                    left.first()
                        .and_then(|row| before.check_fingerprints.get(&row.pane))
                        .map(String::as_str),
                    right
                        .first()
                        .and_then(|row| after.check_fingerprints.get(&row.pane))
                        .map(String::as_str),
                );
                let change = compare_row(&left, &right, inputs, fingerprints);
                if changes_only && change == Change::Unchanged {
                    return None;
                }
                Some(Row {
                    ssh_destination: destination.into(),
                    path: path.into(),
                    change,
                    before: left.into_iter().map(Observation::from).collect(),
                    after: right.into_iter().map(Observation::from).collect(),
                })
            })
            .collect();
        Self {
            format: "w11term-sftp-deployment-comparison",
            schema_version: 1,
            baseline_match,
            policy_match,
            before: (&before.evidence).into(),
            after: (&after.evidence).into(),
            rows,
            unidentified,
        }
    }

    pub fn write_text(&self, mut out: impl Write) -> io::Result<()> {
        writeln!(
            out,
            "Before  {} · {}",
            status_label(Some(self.before.status)),
            safe_text(&self.before.policy)
        )?;
        writeln!(
            out,
            "After   {} · {}",
            status_label(Some(self.after.status)),
            safe_text(&self.after.policy)
        )?;
        writeln!(
            out,
            "Baseline  {} · Policy criteria  {}",
            self.baseline_match.label(),
            self.policy_match.label()
        )?;
        writeln!(out, "Outcome\tSSH destination\tFolder\tBefore\tAfter")?;
        for row in &self.rows {
            writeln!(
                out,
                "{}\t{}\t{}\t{}\t{}",
                row.change.label(),
                table_cell(&row.ssh_destination),
                table_cell(&row.path),
                describe(&row.before),
                describe(&row.after),
            )?;
        }
        for (side, targets) in [
            ("Before", &self.unidentified.before),
            ("After", &self.unidentified.after),
        ] {
            for target in targets {
                writeln!(
                    out,
                    "{side} pane {} · Destination unavailable · {}",
                    target.pane,
                    table_cell(&target.path)
                )?;
            }
        }
        Ok(())
    }
}

fn table_cell(value: &str) -> String {
    safe_text(value).replace('\t', "\\t")
}

fn describe(observations: &[Observation]) -> String {
    if observations.is_empty() {
        return "—".into();
    }
    observations
        .iter()
        .map(|target| {
            let status = status_label(target.status);
            target.changed_path_count.map_or_else(
                || format!("pane {} · {status}", target.pane),
                |changed| format!("pane {} · {status} · {changed} changed", target.pane),
            )
        })
        .collect::<Vec<_>>()
        .join("; ")
}

fn status_label(status: Option<Status>) -> &'static str {
    match status {
        Some(Status::Passed) => "Passed",
        Some(Status::Exceeded) => "Policy exceeded",
        Some(Status::Inconclusive) => "Inconclusive",
        None => "Unavailable",
    }
}

fn match_baseline(before: &Reference, after: &Reference) -> Match {
    if before.path != after.path
        || before.ssh_destination != after.ssh_destination
        || before.saved_unix_seconds != after.saved_unix_seconds
    {
        return Match::Different;
    }
    match (
        before.archive_sha256.as_ref(),
        after.archive_sha256.as_ref(),
    ) {
        (Some(before), Some(after)) if before == after => Match::Same,
        (Some(_), Some(_)) => Match::Different,
        _ => Match::Unknown,
    }
}

fn compare_row(
    before: &[&Target],
    after: &[&Target],
    (baseline, policy): (Match, Match),
    (before_check, after_check): (Option<&str>, Option<&str>),
) -> Change {
    let (left, right) = match (before, after) {
        ([left], [right]) => (*left, *right),
        ([_], []) => return Change::OnlyBefore,
        ([], [_]) => return Change::OnlyAfter,
        _ => return Change::Ambiguous,
    };
    let (Some(left_check), Some(right_check)) = (&left.check, &right.check) else {
        return Change::Inconclusive;
    };
    if !left.has_report()
        || !right.has_report()
        || before_check.is_none()
        || after_check.is_none()
        || matches!(left_check.status, Status::Inconclusive)
        || matches!(right_check.status, Status::Inconclusive)
    {
        return Change::Inconclusive;
    }
    if baseline == Match::Different || policy == Match::Different {
        return Change::DifferentInputs;
    }
    if baseline == Match::Unknown || policy == Match::Unknown {
        return Change::UnverifiedInputs;
    }
    match (left_check.status, right_check.status) {
        (Status::Passed, Status::Exceeded) => Change::Regressed,
        (Status::Exceeded, Status::Passed) => Change::Recovered,
        _ if before_check != after_check => Change::Changed,
        _ => Change::Unchanged,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(pane: u64, destination: Option<&str>, status: Status) -> Target {
        Target {
            pane: NonZeroU64::new(pane).unwrap(),
            path: "/deployment".into(),
            ssh_destination: destination.map(str::to_owned),
            connection_generation: NonZeroU64::new(1),
            check: destination.map(|_| Check {
                status,
                changed_path_count: 0,
            }),
            error: destination.is_none().then(|| "No connection".into()),
            report: destination.map(|_| ReportFile {
                bytes: 1,
                sha256: "0".repeat(64),
            }),
        }
    }

    fn run(targets: Vec<Target>) -> VerifiedRun {
        let check_fingerprints = targets
            .iter()
            .filter(|target| target.has_report())
            .map(|target| (target.pane, "same findings".into()))
            .collect();
        VerifiedRun {
            evidence: DeploymentEvidence {
                format: FORMAT.into(),
                schema_version: VERSION,
                completed_unix_seconds: 2,
                status: Status::Passed,
                reference: Reference {
                    path: "/baseline".into(),
                    ssh_destination: None,
                    saved_unix_seconds: 1,
                    archive_sha256: Some("0".repeat(64)),
                },
                policy: "policy.json".into(),
                roster: None,
                targets,
            },
            criteria: Some(Criteria::default()),
            check_fingerprints,
        }
    }

    #[test]
    fn ambiguities_and_unknown_destinations_are_retained_without_reusing_pane_ids() {
        let before = run(vec![
            target(1, Some("ops@duplicate:22"), Status::Passed),
            target(2, Some("ops@duplicate:22"), Status::Passed),
            target(3, Some("ops@server:22"), Status::Passed),
            target(4, Some("ops@unchanged:22"), Status::Passed),
            target(5, None, Status::Inconclusive),
        ]);
        let after = run(vec![
            target(7, Some("ops@duplicate:22"), Status::Passed),
            target(3, Some("ops@server:2222"), Status::Exceeded),
            target(8, Some("ops@unchanged:22"), Status::Passed),
        ]);
        let comparison = Comparison::build(&before, &after, true);
        assert_eq!(
            comparison
                .rows
                .iter()
                .map(|row| row.change)
                .collect::<Vec<_>>(),
            [Change::Ambiguous, Change::OnlyBefore, Change::OnlyAfter]
        );
        assert_eq!(comparison.rows[0].before.len(), 2);
        assert_eq!(comparison.unidentified.before[0].pane.get(), 5);
    }

    #[test]
    fn compares_finding_content_and_requires_both_verified_inputs() {
        let before = run(vec![target(1, Some("ops@server:22"), Status::Exceeded)]);
        let mut after = run(vec![target(2, Some("ops@server:22"), Status::Exceeded)]);
        after.evidence.policy = "renamed policy.json".into();
        after
            .check_fingerprints
            .insert(NonZeroU64::new(2).unwrap(), "different findings".into());
        let change = |after: &VerifiedRun| Comparison::build(&before, after, true).rows[0].change;
        assert_eq!(change(&after), Change::Changed);
        after.evidence.targets[0].check.as_mut().unwrap().status = Status::Passed;
        assert_eq!(change(&after), Change::Recovered);
        after.evidence.reference.archive_sha256 = None;
        assert_eq!(change(&after), Change::UnverifiedInputs);
        after.evidence.reference.archive_sha256 = Some("1".repeat(64));
        assert_eq!(change(&after), Change::DifferentInputs);
        after.evidence.reference.archive_sha256 = before.evidence.reference.archive_sha256.clone();
        after.criteria.as_mut().unwrap().max_changed_paths = 1;
        assert_eq!(change(&after), Change::DifferentInputs);
    }
}
