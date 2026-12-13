use super::*;
use crate::{
    diagnostic_text::ssh_endpoint,
    sftp::{
        DeploymentInput, FolderComparisonReport, FolderComparisonScope, FolderFileCheck,
        FolderInventory, FolderReportEndpoint, Job, Operation, TransferCancel, VerifiedFolderFile,
        compare_folder_inventories,
        folder_check::{Criteria, DeploymentPolicy, evaluate},
        open_folder_reference_input, open_policy_input, valid_comparison_file_path,
        valid_deployment_timeout, valid_folder_comparison_root, write_folder_reference,
    },
    ssh::triage::diagnostic_destination,
    transcript,
};
use std::{collections::BTreeSet, io, num::NonZeroU64, time::SystemTime};
use tokio::time::Instant;

mod batch;
pub use batch::{
    SFTP_DEPLOYMENT_MAX_TARGETS, SftpDeploymentBatch, SftpDeploymentFindings,
    SftpDeploymentSummary, SftpDeploymentTarget, SftpRosterMember, SftpRosterSelection,
    SftpRosterSnapshot,
};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SftpFolderSelection {
    pub pane: NonZeroU64,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection_generation: Option<NonZeroU64>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum SftpFolderReference {
    Live(SftpFolderSelection),
    Saved { file: PathBuf },
}

struct LiveFolder {
    pane: Pane,
    path: String,
    side: &'static str,
    generation: u64,
    endpoint: FolderReportEndpoint<'static>,
}

struct FolderProbe {
    pane: Pane,
    selection: SftpFolderSelection,
    side: &'static str,
    response: oneshot::Receiver<crate::session::PaneInspection>,
}

// Queued SFTP jobs can outlive the request future that submitted them.
#[derive(Default)]
struct CancelFolderScan(TransferCancel);

impl Drop for CancelFolderScan {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

struct DeploymentScan {
    sha256_paths: Arc<[String]>,
    scope: Option<FolderComparisonScope>,
}

impl DeploymentScan {
    fn new(reference: &FolderInventory, criteria: &Criteria) -> Self {
        let scope = criteria.inventory_scope();
        Self {
            sha256_paths: reference
                .sha256
                .keys()
                .filter(|path| criteria.includes(path))
                .cloned()
                .collect(),
            scope: (!scope.is_full()).then_some(scope),
        }
    }

    async fn capture(
        &self,
        current: &LiveFolder,
        cancel: TransferCancel,
        deadline: Instant,
    ) -> Result<FolderInventory> {
        ensure!(!cancel.is_cancelled(), "The deployment check was stopped");
        ensure!(
            Instant::now() < deadline,
            "Timed out before capturing the current folder"
        );
        current
            .capture(
                self.sha256_paths.clone(),
                true,
                self.scope.clone(),
                cancel,
                deadline,
            )
            .await
    }
}

struct CapturedReference {
    inventory: FolderInventory,
    destination: Option<String>,
    receipt: Value,
    archive_sha256: Option<String>,
}

struct CompletedComparison {
    report: FolderComparisonReport,
    reference: Value,
    current: Value,
}

impl CompletedComparison {
    fn save(&self, path: &Path) -> Result<()> {
        transcript::save_with(path, false, |file| self.report.write(file))
    }
}

impl Registry {
    pub(super) async fn save_sftp_folder_reference(
        &self,
        source: SftpFolderSelection,
        sha256_paths: Vec<String>,
        timeout_seconds: u64,
        output_file: PathBuf,
    ) -> Result<Value> {
        let paths = checked_hash_paths(sha256_paths)?;
        check_output(&output_file, "folder reference").await?;
        let deadline = comparison_deadline(timeout_seconds)?;
        let source = self.live_folder(source, deadline, "reference").await?;
        let cancel = CancelFolderScan::default();
        let inventory = source
            .capture(paths, false, None, cancel.0.clone(), deadline)
            .await?;
        tokio::task::spawn_blocking(move || {
            let destination = source.destination();
            transcript::save_with(&output_file, false, |file| {
                write_folder_reference(file, &inventory, Some(destination))
                    .map_err(io::Error::other)
            })?;
            Ok(json!({
                "reference_path": output_file,
                "reference": source.receipt(),
                "sha256_files": inventory.sha256.len(),
            }))
        })
        .await
        .context("Saving the SFTP folder reference")?
    }

    pub(super) async fn compare_sftp_folders(
        &self,
        reference: SftpFolderReference,
        current: SftpFolderSelection,
        sha256_paths: Vec<String>,
        timeout_seconds: u64,
        output_file: PathBuf,
    ) -> Result<Value> {
        let paths = checked_hash_paths(sha256_paths)?;
        check_output(&output_file, "folder comparison report").await?;
        let cancel = CancelFolderScan::default();
        let (reference, inventory, current) = match reference {
            SftpFolderReference::Live(reference) => {
                let deadline = comparison_deadline(timeout_seconds)?;
                let (reference, current) = tokio::try_join!(
                    self.live_folder(reference, deadline, "reference"),
                    self.live_folder(current, deadline, "current"),
                )?;
                ensure!(
                    reference.pane.id != current.pane.id
                        || reference.generation == current.generation,
                    "The SSH connection changed while selecting both folders"
                );
                let captures = tokio::try_join!(
                    reference.capture(paths.clone(), false, None, cancel.0.clone(), deadline),
                    current.capture(paths, false, None, cancel.0.clone(), deadline),
                );
                // A failed side should also stop the other inventory or hash in progress.
                cancel.0.cancel();
                let (before, after) = captures?;
                (
                    CapturedReference {
                        inventory: before,
                        destination: Some(reference.destination()),
                        receipt: reference.receipt(),
                        archive_sha256: None,
                    },
                    after,
                    current,
                )
            }
            SftpFolderReference::Saved { file } => {
                let (reference, paths) = read_saved_reference(file, paths).await?;
                let deadline = comparison_deadline(timeout_seconds)?;
                let current = self.live_folder(current, deadline, "current").await?;
                let after = current
                    .capture(paths, true, None, cancel.0.clone(), deadline)
                    .await?;
                (reference, after, current)
            }
        };
        tokio::task::spawn_blocking(move || {
            let capture = complete_comparison(reference, inventory, current)?;
            capture.save(&output_file)?;
            Ok(json!({
                "report_path": output_file,
                "reference": capture.reference,
                "current": capture.current,
                "sha256_checks": capture.report.checks.len(),
            }))
        })
        .await
        .context("Saving the SFTP folder comparison report")?
    }

    pub(super) async fn check_sftp_deployment(
        &self,
        reference_file: PathBuf,
        policy_file: PathBuf,
        current: SftpFolderSelection,
        timeout_seconds: u64,
        report_file: Option<PathBuf>,
    ) -> Result<Value> {
        if let Some(report_file) = &report_file {
            check_output(report_file, "folder comparison report").await?;
        }
        let (policy, reference) = read_deployment_inputs(
            DeploymentInput::Selected(reference_file),
            DeploymentInput::Selected(policy_file),
        )
        .await?;
        let cancel = CancelFolderScan::default();
        let (after, current) = self
            .capture_deployment_inventory(
                &reference.inventory,
                &policy.criteria,
                current,
                timeout_seconds,
                cancel.0.clone(),
            )
            .await?;
        tokio::task::spawn_blocking(move || {
            let mut capture = complete_comparison(reference, after, current)?;
            if let Some(path) = &report_file {
                capture.report.deployment_policy = Some(policy.clone());
                capture.save(path)?;
            }
            let check = evaluate(&capture.report, &policy.criteria);
            Ok(json!({
                "check": check,
                "reference": capture.reference,
                "current": capture.current,
                "report_path": report_file,
            }))
        })
        .await
        .context("Evaluating the SFTP deployment check")?
    }

    /// Capture evidence against an already loaded saved baseline.
    pub async fn capture_sftp_deployment(
        &self,
        reference: Arc<FolderInventory>,
        criteria: &Criteria,
        current: SftpFolderSelection,
        cancel: TransferCancel,
    ) -> Result<FolderComparisonReport> {
        criteria.validate()?;
        let destination = reference
            .saved_source
            .as_ref()
            .context("Load a saved folder reference before checking a deployment")?
            .endpoint
            .clone();
        let (after, current) = self
            .capture_deployment_inventory(
                &reference,
                criteria,
                current,
                crate::sftp::DEFAULT_TIMEOUT,
                cancel,
            )
            .await?;
        tokio::task::spawn_blocking(move || build_report(&reference, destination, after, current))
            .await
            .context("Comparing the SFTP deployment with the saved baseline")?
    }

    async fn capture_deployment_inventory(
        &self,
        reference: &FolderInventory,
        criteria: &Criteria,
        current: SftpFolderSelection,
        timeout_seconds: u64,
        cancel: TransferCancel,
    ) -> Result<(FolderInventory, LiveFolder)> {
        ensure!(!cancel.is_cancelled(), "The deployment check was stopped");
        let scan = DeploymentScan::new(reference, criteria);
        let deadline = comparison_deadline(timeout_seconds)?;
        let current = self.live_folder(current, deadline, "current").await?;
        let after = scan.capture(&current, cancel.clone(), deadline).await;
        if after.is_err() {
            cancel.cancel();
        }
        Ok((after?, current))
    }

    async fn live_folder(
        &self,
        selection: SftpFolderSelection,
        deadline: Instant,
        side: &'static str,
    ) -> Result<LiveFolder> {
        self.probe_folder(selection, side)?.resolve(deadline).await
    }

    fn probe_folder(
        &self,
        selection: SftpFolderSelection,
        side: &'static str,
    ) -> Result<FolderProbe> {
        ensure!(
            valid_folder_comparison_root(&selection.path),
            "Use canonical absolute SFTP folder paths as shown by realpath"
        );
        let pane = self.pane(selection.pane.get())?;
        let (reply, response) = oneshot::channel();
        pane.input
            .send(Command::ReadModes(reply))
            .with_context(|| format!("The {side} pane is closed"))?;
        Ok(FolderProbe {
            pane,
            selection,
            side,
            response,
        })
    }
}

impl FolderProbe {
    async fn resolve(self, deadline: Instant) -> Result<LiveFolder> {
        let Self {
            pane,
            selection,
            side,
            response,
        } = self;
        let snapshot = tokio::time::timeout_at(deadline, response)
            .await
            .with_context(|| format!("Timed out selecting the {side} SSH connection"))?
            .with_context(|| format!("The {side} pane is closed"))?;
        ensure!(
            selection
                .connection_generation
                .is_none_or(|generation| generation.get() == snapshot.connection_generation),
            "The {side} SSH connection changed"
        );
        let route = snapshot
            .ssh
            .with_context(|| format!("The {side} pane needs an authenticated SSH connection"))?;
        let peer = &route.destination;
        Ok(LiveFolder {
            pane,
            path: selection.path,
            side,
            generation: snapshot.connection_generation,
            endpoint: FolderReportEndpoint {
                host: peer.host.clone().into(),
                user: peer.user.clone().into(),
                port: peer.port,
            },
        })
    }
}

async fn read_deployment_inputs(
    reference_file: DeploymentInput<PathBuf>,
    policy_file: DeploymentInput<PathBuf>,
) -> Result<(DeploymentPolicy, CapturedReference)> {
    tokio::task::spawn_blocking(move || {
        let policy = DeploymentPolicy::new(policy_file.value(), open_policy_input(&policy_file)?);
        Ok((policy, open_saved_reference(reference_file)?))
    })
    .await
    .context("Loading the SFTP deployment check inputs")?
}

impl LiveFolder {
    fn destination(&self) -> String {
        let endpoint = &self.endpoint;
        ssh_endpoint(&endpoint.user, &endpoint.host, endpoint.port)
    }

    fn receipt(&self) -> Value {
        json!({
            "pane": self.pane.id,
            "connection_generation": self.generation,
            "path": self.path,
            "ssh_destination": self.destination(),
        })
    }

    async fn capture(
        &self,
        sha256_paths: Arc<[String]>,
        allow_missing_hash_paths: bool,
        scope: Option<FolderComparisonScope>,
        cancel: TransferCancel,
        deadline: Instant,
    ) -> Result<FolderInventory> {
        let side = self.side;
        let (reply, response) = oneshot::channel();
        self.pane
            .input
            .send(Command::Sftp(Job {
                expected_generation: Some(self.generation),
                operation: Operation::CaptureFolderComparisonSide {
                    path: self.path.clone(),
                    sha256_paths,
                    allow_missing_hash_paths,
                    scope,
                },
                deadline,
                reply,
                progress: None,
                cancel: Some(cancel),
            }))
            .with_context(|| format!("The {side} pane is closed"))?;
        let value = tokio::time::timeout_at(deadline, response)
            .await
            .with_context(|| format!("Timed out capturing the {side} folder"))?
            .with_context(|| format!("The {side} pane disconnected during capture"))?
            .map_err(anyhow::Error::msg)
            .with_context(|| format!("Could not capture the {side} folder"))?;
        serde_json::from_value(value).with_context(|| format!("Invalid {side} SFTP capture"))
    }
}

fn comparison_deadline(seconds: u64) -> Result<Instant> {
    ensure!(
        valid_deployment_timeout(seconds),
        "SFTP timeout must be 1..=3600 seconds"
    );
    Ok(Instant::now() + Duration::from_secs(seconds))
}

fn checked_hash_paths(paths: Vec<String>) -> Result<Arc<[String]>> {
    let mut selected = BTreeSet::new();
    for path in &paths {
        ensure!(
            valid_comparison_file_path(path),
            "Invalid relative SHA-256 path {path:?}"
        );
        ensure!(selected.insert(path), "Duplicate SHA-256 path {path:?}");
    }
    Ok(paths.into())
}

async fn check_output(path: &Path, label: &'static str) -> Result<()> {
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || diagnostic_destination(&path, label).map(|_| ())).await?
}

async fn read_saved_reference(
    file: PathBuf,
    paths: Arc<[String]>,
) -> Result<(CapturedReference, Arc<[String]>)> {
    tokio::task::spawn_blocking(move || {
        let reference = open_saved_reference(DeploymentInput::Selected(file))?;
        let paths = if paths.is_empty() {
            reference.inventory.sha256.keys().cloned().collect()
        } else {
            for path in paths.iter() {
                ensure!(
                    reference.inventory.sha256.contains_key(path),
                    "No saved SHA-256 for {path:?} in the folder reference"
                );
            }
            paths
        };
        Ok((reference, paths))
    })
    .await?
}

fn open_saved_reference(file: DeploymentInput<PathBuf>) -> Result<CapturedReference> {
    let (inventory, digest) = open_folder_reference_input(&file)
        .with_context(|| format!("Opening folder reference {}", file.value().display()))?;
    let source = inventory
        .saved_source
        .as_ref()
        .context("Missing saved folder source")?;
    let receipt = json!({
        "file": file.into_inner(),
        "path": inventory.root,
        "ssh_destination": source.endpoint,
        "saved_unix_seconds": source.saved_unix_seconds,
    });
    Ok(CapturedReference {
        destination: source.endpoint.clone(),
        inventory,
        receipt,
        archive_sha256: Some(digest),
    })
}

fn complete_comparison(
    reference: CapturedReference,
    after: FolderInventory,
    current: LiveFolder,
) -> Result<CompletedComparison> {
    let receipt = current.receipt();
    Ok(CompletedComparison {
        report: build_report(&reference.inventory, reference.destination, after, current)?,
        reference: reference.receipt,
        current: receipt,
    })
}

fn build_report(
    reference: &FolderInventory,
    reference_destination: Option<String>,
    after: FolderInventory,
    current: LiveFolder,
) -> Result<FolderComparisonReport> {
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .ok()
        .map(|time| time.as_secs());
    let checks = after
        .sha256
        .iter()
        .map(|(path, current_sha256)| {
            let reference_sha256 = reference
                .sha256
                .get(path)
                .context("Missing captured reference SHA-256")?;
            Ok((
                path.clone(),
                FolderFileCheck {
                    completed_at_unix_seconds: stamp,
                    digests: VerifiedFolderFile {
                        reference_sha256: reference_sha256.clone(),
                        current_sha256: current_sha256.clone(),
                    },
                },
            ))
        })
        .collect::<Result<BTreeMap<_, _>>>()?;
    let comparison = compare_folder_inventories(reference, after);
    let destination = current.destination();
    Ok(FolderComparisonReport {
        comparison,
        deployment_policy: None,
        ssh: current.endpoint,
        reference_destination,
        current_destination: Some(destination),
        has_matching_file_rows: true,
        checks,
    })
}
