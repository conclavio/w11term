use super::*;
use std::{collections::BTreeMap, io::Write};

pub mod archive;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Match {
    Same,
    Different,
    Unknown,
}

impl Match {
    pub fn label(self) -> &'static str {
        match self {
            Self::Same => "Same",
            Self::Different => "Different",
            Self::Unknown => "Unknown",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Change {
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
    pub fn label(self) -> &'static str {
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
pub struct Run {
    pub completed_unix_seconds: u64,
    pub status: Status,
    reference: Reference,
    pub policy: String,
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
pub struct Observation {
    pub pane: NonZeroU64,
    pub path: String,
    pub status: Option<Status>,
    pub changed_path_count: Option<usize>,
    pub report_verified: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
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
pub struct Row {
    pub ssh_destination: String,
    pub path: String,
    pub change: Change,
    pub before: Vec<Observation>,
    pub after: Vec<Observation>,
}

#[derive(Default, Serialize)]
pub struct Unidentified {
    pub before: Vec<Observation>,
    pub after: Vec<Observation>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GateStatus {
    Passed,
    Regressed,
    Inconclusive,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct RegressionGate {
    pub status: GateStatus,
    pub verified_pairs: usize,
    pub regressions: usize,
    pub unresolved_entries: usize,
}

impl RegressionGate {
    fn evaluate(rows: &[Row], unidentified: &Unidentified) -> Self {
        let verified_pairs = rows
            .iter()
            .filter(|row| {
                matches!(
                    row.change,
                    Change::Unchanged | Change::Changed | Change::Regressed | Change::Recovered
                )
            })
            .count();
        let regressions = rows
            .iter()
            .filter(|row| row.change == Change::Regressed)
            .count();
        let unresolved_entries =
            rows.len() - verified_pairs + unidentified.before.len() + unidentified.after.len();
        let status = if regressions > 0 {
            GateStatus::Regressed
        } else if unresolved_entries > 0 || verified_pairs == 0 {
            GateStatus::Inconclusive
        } else {
            GateStatus::Passed
        };
        Self {
            status,
            verified_pairs,
            regressions,
            unresolved_entries,
        }
    }
}

impl std::fmt::Display for RegressionGate {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let status = match self.status {
            GateStatus::Passed => "Passed",
            GateStatus::Regressed => "Regressed",
            GateStatus::Inconclusive => "Inconclusive",
        };
        write!(
            out,
            "Regression gate  {status} · Verified pairs  {} · Regressions  {} · Unresolved  {}",
            self.verified_pairs, self.regressions, self.unresolved_entries,
        )
    }
}

#[derive(Serialize)]
pub struct Comparison {
    format: &'static str,
    schema_version: u8,
    pub baseline_match: Match,
    pub policy_match: Match,
    pub before: Run,
    pub after: Run,
    pub rows: Vec<Row>,
    pub unidentified: Unidentified,
    #[serde(skip)]
    pub regression_gate: RegressionGate,
}

type PairedTargets<'a> = [Vec<&'a Target>; 2];

struct VerifiedRun {
    evidence: DeploymentEvidence,
    criteria: Option<Criteria>,
    check_fingerprints: BTreeMap<NonZeroU64, String>,
}

struct VerifiedArchive {
    run: VerifiedRun,
    reader: ZipArchive<BufReader<File>>,
}

impl VerifiedArchive {
    fn open(path: &Path, cancel: Option<&TransferCancel>) -> Result<Self> {
        Self::verify(SavedBundle::open(path)?, cancel)
    }

    fn verify(mut bundle: SavedBundle, cancel: Option<&TransferCancel>) -> Result<Self> {
        let mut check_fingerprints = BTreeMap::new();
        let criteria = bundle.verify_all_with(cancel, |target, report| {
            let policy = report
                .deployment_policy
                .as_ref()
                .context("Missing verified deployment policy")?;
            let outcome = evaluate(report, &policy.criteria);
            check_fingerprints.insert(target.pane, digest(&serde_json::to_vec(&outcome)?));
            Ok(())
        })?;
        Ok(Self {
            run: VerifiedRun {
                evidence: bundle.evidence,
                criteria,
                check_fingerprints,
            },
            reader: bundle.archive,
        })
    }

    fn into_source(self) -> OpenedDeploymentEvidence {
        OpenedDeploymentEvidence {
            evidence: self.run.evidence,
            file: Mutex::new(self.reader.into_inner().into_inner()),
        }
    }
}

fn open_archive(path: &Path, cancel: Option<&TransferCancel>) -> Result<VerifiedArchive> {
    ensure!(
        !cancel.is_some_and(TransferCancel::is_cancelled),
        "Stopped comparing deployment evidence"
    );
    VerifiedArchive::open(path, cancel)
}

fn open_pair(
    before: &Path,
    after: &Path,
    cancel: Option<&TransferCancel>,
) -> Result<[VerifiedArchive; 2]> {
    Ok([
        open_archive(before, cancel).context("Opening the before deployment run")?,
        open_archive(after, cancel).context("Opening the after deployment run")?,
    ])
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Before,
    After,
}

impl Side {
    pub fn label(self) -> &'static str {
        match self {
            Self::Before => "Before",
            Self::After => "After",
        }
    }
}

/// Holds both verified archives for opening their original captured reports.
pub struct OpenedComparison {
    pub comparison: Comparison,
    before: OpenedDeploymentEvidence,
    after: OpenedDeploymentEvidence,
    // Windows must close the archive handle before its temporary directory can be removed.
    _temporary: Option<tempfile::TempDir>,
}

/// A verified earlier run kept open until a new deployment check completes.
pub struct EarlierRun(VerifiedArchive);

#[derive(Serialize)]
pub struct EarlierInputVerification {
    pub baseline_match: Match,
    pub policy_match: Match,
    pub eligible_reports: usize,
}

/// A selected earlier archive or a path and digest recorded together in saved settings.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum EarlierEvidence {
    Pinned { path: PathBuf, sha256: String },
    Unpinned(PathBuf),
}

impl EarlierEvidence {
    pub fn path(&self) -> &Path {
        match self {
            Self::Pinned { path, .. } | Self::Unpinned(path) => path,
        }
    }

    pub(in crate::sftp) fn path_mut(&mut self) -> &mut PathBuf {
        match self {
            Self::Pinned { path, .. } | Self::Unpinned(path) => path,
        }
    }

    pub(in crate::sftp) fn pin_input(
        input: &DeploymentInput<Self>,
        cancel: &TransferCancel,
    ) -> Result<DeploymentInput<Self>> {
        let expected = match input.value() {
            Self::Pinned { sha256, .. } => Some(sha256.as_str()),
            Self::Unpinned(_) => None,
        };
        let (mut bundle, sha256) =
            SavedBundle::open_fingerprinted(input.as_ref().map(Self::path), expected, cancel)
                .context("Verifying the earlier deployment evidence for settings")?;
        bundle.verify_all(Some(cancel))?;
        Ok(input.as_ref().map(|earlier| Self::Pinned {
            path: earlier.path().to_owned(),
            sha256,
        }))
    }
}

impl EarlierRun {
    pub fn open(input: &EarlierEvidence, cancel: &TransferCancel) -> Result<Self> {
        Self::open_with(DeploymentInput::Selected(input), cancel)
    }

    pub fn open_input(
        input: &DeploymentInput<EarlierEvidence>,
        cancel: &TransferCancel,
    ) -> Result<Self> {
        Self::open_with(input.as_ref(), cancel)
    }

    fn open_with(
        input: DeploymentInput<&EarlierEvidence>,
        cancel: &TransferCancel,
    ) -> Result<Self> {
        let archive = (|| {
            ensure!(
                !cancel.is_cancelled(),
                "Stopped comparing deployment evidence"
            );
            let evidence = *input.value();
            let path = input.map(EarlierEvidence::path);
            let bundle = match evidence {
                EarlierEvidence::Pinned { sha256, .. } => {
                    SavedBundle::open_fingerprinted(path, Some(sha256), cancel)?.0
                }
                EarlierEvidence::Unpinned(_) => {
                    let (file, _) = SavedBundle::open_file(path)?;
                    SavedBundle::read(file)?
                }
            };
            VerifiedArchive::verify(bundle, Some(cancel))
        })();
        archive
            .map(Self)
            .context("Opening the earlier deployment evidence")
    }

    pub(in crate::sftp) fn verify_inputs(
        &self,
        reference: &Reference,
        criteria: &Criteria,
        current_root: &str,
    ) -> EarlierInputVerification {
        let run = &self.0.run;
        let mut destinations = BTreeMap::new();
        for target in &run.evidence.targets {
            if target.path == current_root
                && let Some(destination) = target.ssh_destination.as_deref()
                && criteria
                    .current
                    .destination
                    .as_deref()
                    .is_none_or(|expected| expected == destination)
            {
                destinations
                    .entry(destination)
                    .and_modify(|has_report| *has_report = false)
                    .or_insert_with(|| {
                        target.has_report()
                            && target
                                .check
                                .as_ref()
                                .is_some_and(|check| check.status != Status::Inconclusive)
                    });
            }
        }
        EarlierInputVerification {
            baseline_match: match_baseline(&run.evidence.reference, reference),
            policy_match: match_criteria(run.criteria.as_ref(), Some(criteria)),
            eligible_reports: destinations
                .into_values()
                .filter(|has_report| *has_report)
                .count(),
        }
    }

    pub fn compare_with(self, after: &Path, cancel: &TransferCancel) -> Result<OpenedComparison> {
        let after =
            open_archive(after, Some(cancel)).context("Opening the new deployment evidence")?;
        Ok(OpenedComparison::from_archives(self.0, after))
    }
}

impl OpenedComparison {
    pub fn open(before: &Path, after: &Path, cancel: &TransferCancel) -> Result<Self> {
        let [before, after] = open_pair(before, after, Some(cancel))?;
        Ok(Self::from_archives(before, after))
    }

    fn from_archives(before: VerifiedArchive, after: VerifiedArchive) -> Self {
        let comparison = Comparison::build(&before.run, &after.run, false);
        Self {
            comparison,
            before: before.into_source(),
            after: after.into_source(),
            _temporary: None,
        }
    }

    pub(super) fn keep_temporary(&mut self, directory: Option<tempfile::TempDir>) {
        self._temporary = directory;
    }

    pub fn report(&self, side: Side, pane: NonZeroU64) -> Result<FolderComparisonReport> {
        self.source(side).report(pane)
    }

    fn source(&self, side: Side) -> &OpenedDeploymentEvidence {
        match side {
            Side::Before => &self.before,
            Side::After => &self.after,
        }
    }
}

impl Comparison {
    pub fn retain_changes(&mut self) {
        self.rows.retain(|row| row.change != Change::Unchanged);
    }

    pub fn open(before: &Path, after: &Path, changes_only: bool) -> Result<Self> {
        let [before, after] = open_pair(before, after, None)?;
        Ok(Self::build(&before.run, &after.run, changes_only))
    }

    fn build(before: &VerifiedRun, after: &VerifiedRun, changes_only: bool) -> Self {
        let baseline_match = match_baseline(&before.evidence.reference, &after.evidence.reference);
        let policy_match = match_criteria(before.criteria.as_ref(), after.criteria.as_ref());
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
            .map(|((destination, path), [left, right])| {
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
                Row {
                    ssh_destination: destination.into(),
                    path: path.into(),
                    change,
                    before: left.into_iter().map(Observation::from).collect(),
                    after: right.into_iter().map(Observation::from).collect(),
                }
            })
            .collect::<Vec<_>>();
        let regression_gate = RegressionGate::evaluate(&rows, &unidentified);
        let mut comparison = Self {
            format: "w11term-sftp-deployment-comparison",
            schema_version: 1,
            baseline_match,
            policy_match,
            before: (&before.evidence).into(),
            after: (&after.evidence).into(),
            rows,
            unidentified,
            regression_gate,
        };
        if changes_only {
            comparison.retain_changes();
        }
        comparison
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

pub fn status_label(status: Option<Status>) -> &'static str {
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

fn match_criteria(before: Option<&Criteria>, after: Option<&Criteria>) -> Match {
    match before.zip(after) {
        Some((before, after)) if before == after => Match::Same,
        Some(_) => Match::Different,
        None => Match::Unknown,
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
        assert_eq!(
            comparison.regression_gate,
            RegressionGate {
                status: GateStatus::Inconclusive,
                verified_pairs: 1,
                regressions: 0,
                unresolved_entries: 4,
            }
        );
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
        assert_eq!(
            Comparison::build(&before, &after, true)
                .regression_gate
                .status,
            GateStatus::Passed
        );
        after.evidence.targets[0].check.as_mut().unwrap().status = Status::Passed;
        assert_eq!(change(&after), Change::Recovered);
        after.evidence.reference.archive_sha256 = None;
        assert_eq!(change(&after), Change::UnverifiedInputs);
        assert_eq!(
            Comparison::build(&before, &after, true)
                .regression_gate
                .status,
            GateStatus::Inconclusive
        );
        after.evidence.reference.archive_sha256 = Some("1".repeat(64));
        assert_eq!(change(&after), Change::DifferentInputs);
        after.evidence.reference.archive_sha256 = before.evidence.reference.archive_sha256.clone();
        after.criteria.as_mut().unwrap().max_changed_paths = 1;
        assert_eq!(change(&after), Change::DifferentInputs);
        assert_eq!(
            Comparison::build(&before, &after, true)
                .regression_gate
                .status,
            GateStatus::Inconclusive
        );
    }

    #[test]
    fn regression_gate_counts_hidden_matches_and_reports_regressions_despite_gaps() {
        let before = run(vec![target(1, Some("ops@server:22"), Status::Passed)]);
        let same = Comparison::build(&before, &before, true);
        assert!(same.rows.is_empty());
        assert_eq!(same.regression_gate.status, GateStatus::Passed);
        assert_eq!(same.regression_gate.verified_pairs, 1);

        let after = run(vec![
            target(2, Some("ops@server:22"), Status::Exceeded),
            target(3, None, Status::Inconclusive),
        ]);
        assert_eq!(
            Comparison::build(&before, &after, true).regression_gate,
            RegressionGate {
                status: GateStatus::Regressed,
                verified_pairs: 1,
                regressions: 1,
                unresolved_entries: 1,
            }
        );
    }
}
