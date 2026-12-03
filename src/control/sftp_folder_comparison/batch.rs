use super::*;
use crate::sftp::folder_check::{CheckResult, RequiredSha256, Status};
use tokio::{sync::Semaphore, task::JoinSet};

const MAX_TARGETS: usize = 16;
const PARALLEL_CHECKS: usize = 3;

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SftpRosterSelection {
    pub window_id: NonZeroU64,
    pub tab_id: NonZeroU64,
    pub path: String,
}

#[derive(Debug)]
pub struct SftpRosterSnapshot {
    pub label: String,
    pub members: Vec<SftpRosterMember>,
}

#[derive(Debug)]
pub struct SftpRosterMember {
    pub pane: NonZeroU64,
    pub connection_generation: Option<NonZeroU64>,
}

#[derive(Serialize)]
struct RosterSource {
    window_id: NonZeroU64,
    tab_id: NonZeroU64,
    label: String,
}

struct CancelBatch(TransferCancel);

impl Drop for CancelBatch {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

struct Batch {
    reference: CapturedReference,
    policy: DeploymentPolicy,
    scan: DeploymentScan,
    deadline: Instant,
    parallel: Semaphore,
    cancel: TransferCancel,
}

#[derive(Serialize)]
struct TargetResult {
    pane: NonZeroU64,
    path: String,
    requested_generation: Option<NonZeroU64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    current: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    check: Option<CheckSummary>,
    #[serde(skip_serializing_if = "Option::is_none")]
    report_path: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Serialize)]
struct CheckSummary {
    status: Status,
    scope_covered: bool,
    observed_paths: usize,
    changed_path_count: usize,
    source_issue_count: usize,
    needs_inspection_count: usize,
    unobserved_prefix_count: usize,
    required_sha256: DigestCounts,
}

#[derive(Default, Serialize)]
struct DigestCounts {
    matched: usize,
    mismatched: usize,
    unavailable: usize,
    missing: usize,
}

impl From<CheckResult<'_>> for CheckSummary {
    fn from(check: CheckResult<'_>) -> Self {
        let mut digests = DigestCounts::default();
        for result in check.required_sha256.values() {
            *match result {
                RequiredSha256::Match => &mut digests.matched,
                RequiredSha256::Mismatch => &mut digests.mismatched,
                RequiredSha256::Unavailable => &mut digests.unavailable,
                RequiredSha256::Missing => &mut digests.missing,
            } += 1;
        }
        Self {
            status: check.status,
            scope_covered: check.scope_covered,
            observed_paths: check.observed_paths,
            changed_path_count: check.changed_path_count,
            source_issue_count: check.source_issues.len(),
            needs_inspection_count: check.needs_inspection_paths.len(),
            unobserved_prefix_count: check.unobserved_path_prefixes.len(),
            required_sha256: digests,
        }
    }
}

impl Registry {
    pub(in crate::control) async fn check_ssh_group_deployments(
        &self,
        reference_file: PathBuf,
        policy_file: PathBuf,
        roster: SftpRosterSelection,
        timeout_seconds: u64,
        report_directory: Option<PathBuf>,
    ) -> Result<Value> {
        let (reply, response) = oneshot::channel();
        self.window_ui(roster.window_id.get())?(UiRequest::GetSftpDeploymentRoster {
            tab_id: roster.tab_id.get(),
            reply,
        });
        let snapshot = tokio::time::timeout(TIMEOUT, response)
            .await
            .context("Timed out reading the SSH deployment roster")?
            .context("The SSH group window closed during roster selection")?
            .map_err(anyhow::Error::msg)?;
        ensure!(
            !snapshot.members.is_empty(),
            "No checked, shown SSH hosts in this group"
        );
        let targets = snapshot
            .members
            .into_iter()
            .map(|member| SftpFolderSelection {
                pane: member.pane,
                path: roster.path.clone(),
                connection_generation: member.connection_generation,
            })
            .collect();
        let source = RosterSource {
            window_id: roster.window_id,
            tab_id: roster.tab_id,
            label: snapshot.label,
        };
        self.check_deployments(
            reference_file,
            policy_file,
            targets,
            timeout_seconds,
            report_directory,
            Some(source),
        )
        .await
    }

    pub(in crate::control) async fn check_sftp_deployments(
        &self,
        reference_file: PathBuf,
        policy_file: PathBuf,
        targets: Vec<SftpFolderSelection>,
        timeout_seconds: u64,
        report_directory: Option<PathBuf>,
    ) -> Result<Value> {
        self.check_deployments(
            reference_file,
            policy_file,
            targets,
            timeout_seconds,
            report_directory,
            None,
        )
        .await
    }

    async fn check_deployments(
        &self,
        reference_file: PathBuf,
        policy_file: PathBuf,
        targets: Vec<SftpFolderSelection>,
        timeout_seconds: u64,
        report_directory: Option<PathBuf>,
        roster: Option<RosterSource>,
    ) -> Result<Value> {
        ensure!(
            (1..=MAX_TARGETS).contains(&targets.len()),
            "Choose 1 to {MAX_TARGETS} deployment panes"
        );
        let panes: BTreeSet<_> = targets.iter().map(|target| target.pane).collect();
        ensure!(
            panes.len() == targets.len(),
            "Each deployment pane can only be selected once"
        );
        let destinations = report_destinations(report_directory, &targets).await?;
        let (policy, reference) = read_deployment_inputs(reference_file, policy_file).await?;
        let deadline = comparison_deadline(timeout_seconds)?;
        let cancel = CancelBatch(TransferCancel::default());
        let batch = Arc::new(Batch {
            scan: DeploymentScan::new(&reference.inventory, &policy.criteria),
            reference,
            policy,
            deadline,
            parallel: Semaphore::new(PARALLEL_CHECKS),
            cancel: cancel.0.clone(),
        });

        // Request every pane's generation before any worker starts scanning a folder.
        let pending = targets
            .into_iter()
            .zip(destinations)
            .map(|(target, path)| {
                let probe = if roster.is_some() && target.connection_generation.is_none() {
                    Err(anyhow::anyhow!(
                        "The selected SSH pane was disconnected when the roster was read"
                    ))
                } else {
                    self.probe_folder(target.clone(), "current")
                };
                (target, path, probe)
            })
            .collect::<Vec<_>>();
        let mut workers = JoinSet::new();
        for (index, (target, path, probe)) in pending.into_iter().enumerate() {
            let batch = batch.clone();
            workers.spawn(async move { (index, batch.check_target(target, path, probe).await) });
        }
        let mut rows = Vec::with_capacity(panes.len());
        while let Some(row) = workers.join_next().await {
            rows.push(row.context("A deployment check worker failed")?);
        }
        rows.sort_unstable_by_key(|(index, _)| *index);
        let targets: Vec<_> = rows.into_iter().map(|(_, row)| row).collect();
        let status = if targets.iter().any(|row| {
            matches!(
                row.check.as_ref().map(|check| &check.status),
                Some(Status::Exceeded)
            )
        }) {
            Status::Exceeded
        } else if targets.iter().all(|row| {
            row.error.is_none()
                && matches!(
                    row.check.as_ref().map(|check| &check.status),
                    Some(Status::Passed)
                )
        }) {
            Status::Passed
        } else {
            Status::Inconclusive
        };
        let mut result = json!({
            "format": "w11term-sftp-deployment-batch",
            "schema_version": 1,
            "status": status,
            "reference": batch.reference.receipt,
            "policy": batch.policy.name(),
            "targets": targets,
        });
        if let Some(roster) = roster {
            result["roster"] = json!(roster);
        }
        Ok(result)
    }
}

impl Batch {
    async fn check_target(
        self: Arc<Self>,
        target: SftpFolderSelection,
        path: Option<PathBuf>,
        probe: Result<FolderProbe>,
    ) -> TargetResult {
        let mut row = TargetResult {
            pane: target.pane,
            path: target.path,
            requested_generation: target.connection_generation,
            current: None,
            check: None,
            report_path: None,
            error: None,
        };
        let result = async {
            let current = probe?.resolve(self.deadline).await?;
            row.current = Some(current.receipt());
            let _slot = tokio::time::timeout_at(self.deadline, self.parallel.acquire())
                .await
                .context("Timed out waiting to check the current folder")??;
            let after = self
                .scan
                .capture(&current, self.cancel.clone(), self.deadline)
                .await?;
            let batch = self.clone();
            let (check, saved) =
                tokio::task::spawn_blocking(move || batch.finish_target(after, current, path))
                    .await
                    .context("Evaluating the SFTP deployment check")??;
            row.check = Some(check);
            row.report_path = saved?;
            Ok::<_, anyhow::Error>(())
        }
        .await;
        row.error = result.err().map(|error| format!("{error:#}"));
        row
    }

    fn finish_target(
        &self,
        after: FolderInventory,
        current: LiveFolder,
        path: Option<PathBuf>,
    ) -> Result<(CheckSummary, Result<Option<PathBuf>>)> {
        let mut report = build_report(
            &self.reference.inventory,
            self.reference.destination.clone(),
            after,
            current,
        )?;
        let check = evaluate(&report, &self.policy.criteria).into();
        let saved = path
            .map(|path| {
                ensure!(
                    !self.cancel.is_cancelled(),
                    "The deployment check was stopped"
                );
                report.deployment_policy = Some(self.policy.clone());
                transcript::save_with(&path, false, |file| report.write(file))
                    .context("Saving deployment evidence")?;
                Ok(path)
            })
            .transpose();
        Ok((check, saved))
    }
}

async fn report_destinations(
    directory: Option<PathBuf>,
    targets: &[SftpFolderSelection],
) -> Result<Vec<Option<PathBuf>>> {
    let Some(directory) = directory else {
        return Ok(vec![None; targets.len()]);
    };
    ensure!(
        directory.is_absolute(),
        "Choose an absolute directory for deployment evidence"
    );
    let names: Vec<_> = targets
        .iter()
        .map(|target| directory.join(format!("pane-{}.json", target.pane)))
        .collect();
    tokio::task::spawn_blocking(move || {
        names
            .into_iter()
            .map(|path| {
                diagnostic_destination(&path, "deployment evidence")
                    .with_context(|| format!("Checking {}", path.display()))?;
                Ok(Some(path))
            })
            .collect()
    })
    .await
    .context("Checking deployment evidence destinations")?
}
