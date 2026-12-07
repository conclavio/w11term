//! Portable evidence for a completed batch of SSH deployment checks.

use super::{
    DEPLOYMENT_TARGET_LIMIT, FolderComparisonReport, FolderInventory, TransferCancel,
    deployment_settings::{DeploymentInput, open_referenced},
    folder_check::{Criteria, Status, evaluate},
    folder_comparison::REPORT_LIMIT,
    text_preview::read_local_bytes,
    upload_directory::{Source, open_source},
};
use crate::{diagnostic_text::safe_text, transcript};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs::File,
    io::{self, BufReader, Read, Seek, Write},
    num::NonZeroU64,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};
use windows::Win32::Storage::FileSystem::{FILE_READ_DATA, FILE_SHARE_READ};
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

const FORMAT: &str = "w11term-sftp-deployment-evidence";
const VERSION: u8 = 1;
const MANIFEST: &str = "manifest.json";
const MANIFEST_LIMIT: u64 = 512 * 1024;
pub(super) const ZIP_LIMIT: u64 =
    DEPLOYMENT_TARGET_LIMIT as u64 * REPORT_LIMIT.bytes + 16 * 1024 * 1024;

pub mod compare;
pub use compare::EarlierEvidence;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DeploymentEvidence {
    format: String,
    schema_version: u8,
    pub completed_unix_seconds: u64,
    pub status: Status,
    pub reference: Reference,
    pub policy: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub roster: Option<String>,
    pub targets: Vec<Target>,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Reference {
    pub path: String,
    pub ssh_destination: Option<String>,
    saved_unix_seconds: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    archive_sha256: Option<String>,
}

impl Reference {
    pub(super) fn from_saved_inventory(
        inventory: &FolderInventory,
        archive_sha256: String,
    ) -> Result<Self> {
        let source = inventory
            .saved_source
            .as_ref()
            .context("Missing saved folder source")?;
        Ok(Self {
            path: inventory.root.clone(),
            ssh_destination: source.endpoint.clone(),
            saved_unix_seconds: source.saved_unix_seconds,
            archive_sha256: Some(archive_sha256),
        })
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub pane: NonZeroU64,
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ssh_destination: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    connection_generation: Option<NonZeroU64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub check: Option<Check>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    report: Option<ReportFile>,
}

impl Target {
    pub fn has_report(&self) -> bool {
        self.report.is_some()
    }
}

#[derive(Deserialize, Serialize)]
pub struct Check {
    pub status: Status,
    pub changed_path_count: usize,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ReportFile {
    bytes: u64,
    sha256: String,
}

#[derive(Deserialize)]
struct BatchResult {
    format: String,
    schema_version: u8,
    status: Status,
    reference: Reference,
    policy: String,
    roster: Option<Roster>,
    targets: Vec<BatchTarget>,
}

#[derive(Deserialize)]
struct Roster {
    label: String,
}

#[derive(Deserialize)]
struct BatchTarget {
    pane: NonZeroU64,
    path: String,
    requested_generation: Option<NonZeroU64>,
    current: Option<Current>,
    check: Option<Check>,
    report_path: Option<PathBuf>,
    error: Option<String>,
}

#[derive(Deserialize)]
struct Current {
    pane: NonZeroU64,
    path: String,
    connection_generation: NonZeroU64,
    ssh_destination: String,
}

fn report_name(pane: NonZeroU64) -> String {
    format!("pane-{pane}.json")
}

impl DeploymentEvidence {
    fn validate(&self) -> Result<()> {
        ensure!(
            self.format == FORMAT && self.schema_version == VERSION,
            "Unsupported deployment evidence format or version"
        );
        if let Some(digest) = &self.reference.archive_sha256 {
            ensure!(
                super::normalize_sha256(digest)? == *digest,
                "Invalid saved baseline archive SHA-256"
            );
        }
        ensure!(
            (1..=DEPLOYMENT_TARGET_LIMIT).contains(&self.targets.len()),
            "Invalid number of deployment targets"
        );
        let mut panes = BTreeSet::new();
        for target in &self.targets {
            ensure!(
                panes.insert(target.pane),
                "Duplicate deployment pane {}",
                target.pane
            );
            if let Some(report) = &target.report {
                ensure!(
                    target.check.is_some()
                        && target.ssh_destination.is_some()
                        && target.connection_generation.is_some(),
                    "Pane {} has a report without an observed check",
                    target.pane
                );
                ensure!(
                    (1..=REPORT_LIMIT.bytes).contains(&report.bytes),
                    "Invalid report size for pane {}",
                    target.pane
                );
            } else {
                ensure!(
                    target.error.is_some(),
                    "Pane {} is missing its report",
                    target.pane
                );
            }
        }
        let expected = if self.targets.iter().any(|target| {
            target
                .check
                .as_ref()
                .is_some_and(|check| check.status == Status::Exceeded)
        }) {
            Status::Exceeded
        } else if self.targets.iter().all(|target| {
            target.error.is_none()
                && target
                    .check
                    .as_ref()
                    .is_some_and(|check| check.status == Status::Passed)
        }) {
            Status::Passed
        } else {
            Status::Inconclusive
        };
        ensure!(
            self.status == expected,
            "The batch outcome differs from its target outcomes"
        );
        Ok(())
    }

    fn verify_report(&self, target: &Target, bytes: &[u8]) -> Result<FolderComparisonReport> {
        let report = FolderComparisonReport::parse(bytes)?;
        let source = report
            .comparison
            .reference_saved_source
            .as_ref()
            .context("The report needs the recorded baseline source")?;
        ensure!(
            report.comparison.reference_root == self.reference.path
                && report.reference_destination == self.reference.ssh_destination
                && source.saved_unix_seconds == self.reference.saved_unix_seconds,
            "The report was captured against a different baseline"
        );
        ensure!(
            report.comparison.current_root == target.path
                && report.current_destination == target.ssh_destination,
            "The report was captured from a different deployment target"
        );
        let policy = report
            .deployment_policy
            .as_ref()
            .context("The report needs its recorded policy")?;
        ensure!(
            policy.name() == self.policy,
            "The report uses a different deployment policy"
        );
        let evaluated = evaluate(&report, &policy.criteria);
        let expected = target
            .check
            .as_ref()
            .context("Missing deployment check outcome")?;
        ensure!(
            evaluated.status == expected.status
                && evaluated.changed_path_count == expected.changed_path_count,
            "The report does not reproduce the deployment check outcome"
        );
        Ok(report)
    }
}

/// Owns the private staging directory for one deployment check and its final ZIP destination.
pub struct Export {
    stage: tempfile::TempDir,
    destination: PathBuf,
}

/// Builds a published or transient ZIP from the reports produced by one batch.
pub struct BatchArchive {
    export: Export,
    report_directory: Option<PathBuf>,
    temporary: Option<tempfile::TempDir>,
}

impl BatchArchive {
    pub fn new(destination: Option<PathBuf>, report_directory: Option<PathBuf>) -> Result<Self> {
        ensure!(
            destination.is_none() || report_directory.is_none(),
            "Choose a ZIP or a report directory"
        );
        let (destination, temporary) = match destination {
            Some(destination) => (destination, None),
            None => {
                let directory = tempfile::Builder::new()
                    .prefix("w11term-deployment-comparison-")
                    .tempdir()
                    .context("Creating temporary deployment comparison storage")?;
                (directory.path().join("current.zip"), Some(directory))
            }
        };
        Ok(Self {
            export: Export::new(destination)?,
            report_directory,
            temporary,
        })
    }

    pub fn directory(&self) -> &Path {
        self.report_directory
            .as_deref()
            .unwrap_or_else(|| self.export.directory())
    }

    pub fn published_path(&self) -> Option<&Path> {
        self.temporary.is_none().then(|| self.export.destination())
    }

    pub fn private_reports(&self) -> bool {
        self.report_directory.is_none()
    }

    pub fn redact_staging_path(&self, error: &str) -> String {
        self.export.redact_staging_path(error)
    }

    pub fn publish(&self, result: &serde_json::Value, cancel: &TransferCancel) -> Result<()> {
        self.export.publish_from(result, self.directory(), cancel)
    }

    pub fn compare(
        self,
        earlier: compare::EarlierRun,
        cancel: &TransferCancel,
    ) -> Result<compare::OpenedComparison> {
        let mut opened = earlier.compare_with(self.export.destination(), cancel)?;
        opened.keep_temporary(self.temporary);
        Ok(opened)
    }
}

impl Export {
    pub fn new(destination: PathBuf) -> Result<Self> {
        crate::ssh::triage::diagnostic_destination(&destination, "deployment evidence ZIP")?;
        let stage = tempfile::Builder::new()
            .prefix("w11term-deployment-evidence-")
            .tempdir()
            .context("Creating temporary deployment evidence storage")?;
        Ok(Self { stage, destination })
    }

    pub fn directory(&self) -> &Path {
        self.stage.path()
    }

    pub fn destination(&self) -> &Path {
        &self.destination
    }

    pub fn redact_staging_path(&self, error: &str) -> String {
        error.replace(
            self.stage.path().to_string_lossy().as_ref(),
            "temporary deployment evidence",
        )
    }

    /// Publish the exact reports written to this run's staging directory.
    pub fn publish(&self, result: &serde_json::Value, cancel: &TransferCancel) -> Result<()> {
        self.publish_from(result, self.directory(), cancel)
    }

    /// Pack reports written directly to the batch's selected evidence directory.
    pub fn publish_from(
        &self,
        result: &serde_json::Value,
        report_directory: &Path,
        cancel: &TransferCancel,
    ) -> Result<()> {
        ensure_running(cancel)?;
        ensure!(
            report_directory.is_absolute(),
            "Choose an absolute deployment evidence directory"
        );
        self.pack(result, report_directory, cancel)
    }

    fn pack(
        &self,
        result: &serde_json::Value,
        report_directory: &Path,
        cancel: &TransferCancel,
    ) -> Result<()> {
        let batch =
            BatchResult::deserialize(result).context("Reading the deployment batch reply")?;
        ensure!(
            batch.format == "w11term-sftp-deployment-batch" && batch.schema_version == 1,
            "Unsupported deployment batch reply format or version"
        );
        ensure!(
            (1..=DEPLOYMENT_TARGET_LIMIT).contains(&batch.targets.len()),
            "Invalid number of deployment targets"
        );
        let mut evidence = DeploymentEvidence {
            format: FORMAT.into(),
            schema_version: VERSION,
            completed_unix_seconds: SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs(),
            status: batch.status,
            reference: batch.reference,
            policy: batch.policy,
            roster: batch.roster.map(|roster| safe_text(&roster.label)),
            targets: Vec::with_capacity(batch.targets.len()),
        };
        let redaction = if report_directory == self.directory() {
            "temporary deployment evidence"
        } else {
            "deployment evidence directory"
        };
        transcript::save_with_before_publish(
            self.destination(),
            false,
            |output| {
                let write = || -> Result<()> {
                    let mut zip = ZipWriter::new(output);
                    let options = SimpleFileOptions::default()
                        .compression_method(CompressionMethod::Deflated);
                    for source in batch.targets {
                        ensure_running(cancel)?;
                        let mut target = target_from_reply(&source, report_directory, redaction)?;
                        if let Some(path) = source.report_path {
                            let name = report_name(target.pane);
                            ensure!(
                                path == report_directory.join(&name),
                                "The deployment report for pane {} is outside this run's evidence directory",
                                target.pane
                            );
                            let report = read_local_bytes(&path, &REPORT_LIMIT)?;
                            evidence
                                .verify_report(&target, &report)
                                .with_context(|| format!("Checking {name}"))?;
                            zip.start_file(name, options)?;
                            zip.write_all(&report)?;
                            target.report = Some(ReportFile {
                                bytes: report.len() as u64,
                                sha256: digest(&report),
                            });
                        }
                        evidence.targets.push(target);
                    }
                    evidence.validate()?;
                    let mut manifest = serde_json::to_vec_pretty(&evidence)?;
                    manifest.push(b'\n');
                    ensure!(
                        manifest.len() as u64 <= MANIFEST_LIMIT,
                        "Deployment evidence manifest exceeds 512 KiB"
                    );
                    zip.start_file(MANIFEST, options)?;
                    zip.write_all(&manifest)?;
                    zip.finish()?;
                    Ok(())
                };
                write().map_err(io::Error::other)
            },
            || ensure_running(cancel),
        )
    }
}

fn ensure_running(cancel: &TransferCancel) -> Result<()> {
    ensure!(!cancel.is_cancelled(), "Stopped saving deployment evidence");
    Ok(())
}

fn target_from_reply(
    source: &BatchTarget,
    report_directory: &Path,
    redaction: &str,
) -> Result<Target> {
    if let Some(current) = &source.current {
        ensure!(
            current.pane == source.pane
                && current.path == source.path
                && source
                    .requested_generation
                    .is_none_or(|expected| expected == current.connection_generation),
            "The observed deployment target differs from its requested pane, folder, or connection"
        );
    }
    Ok(Target {
        pane: source.pane,
        path: source.path.clone(),
        ssh_destination: source
            .current
            .as_ref()
            .map(|current| current.ssh_destination.clone()),
        connection_generation: source
            .current
            .as_ref()
            .map(|current| current.connection_generation)
            .or(source.requested_generation),
        check: source.check.as_ref().map(|check| Check {
            status: check.status,
            changed_path_count: check.changed_path_count,
        }),
        error: source.error.as_deref().map(|error| {
            safe_text(&error.replace(report_directory.to_string_lossy().as_ref(), redaction))
        }),
        report: None,
    })
}

struct SavedBundle {
    evidence: DeploymentEvidence,
    archive: ZipArchive<BufReader<File>>,
}

impl SavedBundle {
    fn open(path: &Path) -> Result<Self> {
        let (file, _) = Self::open_file(DeploymentInput::Selected(path))?;
        Self::read(file)
    }

    fn open_fingerprinted(
        input: DeploymentInput<&Path>,
        expected: Option<&str>,
        cancel: &TransferCancel,
    ) -> Result<(Self, String)> {
        let (mut file, size) = Self::open_file(input)?;
        let sha256 = super::checksum::hash_local_handle(&mut file, size, Some(ZIP_LIMIT), cancel)?;
        ensure!(
            expected.is_none_or(|expected| expected == sha256),
            "Earlier deployment evidence SHA-256 differs from the saved settings"
        );
        file.rewind()?;
        Ok((Self::read(file)?, sha256))
    }

    fn open_file(input: DeploymentInput<&Path>) -> Result<(File, u64)> {
        let (file, size) = match input {
            DeploymentInput::Selected(path) => {
                let Source::File(file, size) = open_source(path, FILE_READ_DATA, FILE_SHARE_READ)?
                else {
                    anyhow::bail!("Choose a regular deployment evidence ZIP");
                };
                (file, size)
            }
            DeploymentInput::Referenced(path) => {
                let file = open_referenced(path)?;
                let size = file.metadata()?.len();
                (file, size)
            }
        };
        ensure!(
            size <= ZIP_LIMIT,
            "The deployment evidence ZIP exceeds its size limit"
        );
        Ok((file, size))
    }

    fn read(file: File) -> Result<Self> {
        let mut archive =
            ZipArchive::new(BufReader::new(file)).context("Reading the deployment evidence ZIP")?;
        ensure!(
            (1..=DEPLOYMENT_TARGET_LIMIT + 1).contains(&archive.len())
                && !archive.has_duplicate_names()
                && !archive.has_overlapping_entries()?,
            "Invalid deployment evidence ZIP entries"
        );
        let evidence: DeploymentEvidence =
            serde_json::from_slice(&read_entry(&mut archive, MANIFEST, MANIFEST_LIMIT, None)?)
                .context("Reading the deployment evidence manifest")?;
        evidence.validate()?;
        let reports = evidence
            .targets
            .iter()
            .filter_map(|target| Some((target.pane, target.report.as_ref()?)));
        ensure!(
            archive.len() == 1 + reports.clone().count(),
            "The ZIP entries differ from the deployment evidence manifest"
        );
        for (pane, report) in reports {
            let name = report_name(pane);
            validate_entry(&mut archive, &name, REPORT_LIMIT.bytes, Some(report.bytes))?;
        }
        Ok(Self { evidence, archive })
    }

    fn verify_all(&mut self, cancel: Option<&TransferCancel>) -> Result<Option<Criteria>> {
        self.verify_all_with(cancel, |_, _| Ok(()))
    }

    fn verify_all_with(
        &mut self,
        cancel: Option<&TransferCancel>,
        mut observe: impl FnMut(&Target, &FolderComparisonReport) -> Result<()>,
    ) -> Result<Option<Criteria>> {
        let mut criteria = None;
        for target in &self.evidence.targets {
            ensure!(
                !cancel.is_some_and(TransferCancel::is_cancelled),
                "Stopped opening deployment evidence"
            );
            if target.has_report() {
                let (_, report) = read_verified_report(&mut self.archive, &self.evidence, target)?;
                observe(target, &report)?;
                let recorded = report
                    .deployment_policy
                    .context("Missing verified deployment policy")?
                    .criteria;
                if let Some(first) = &criteria {
                    ensure!(
                        first == &recorded,
                        "Deployment reports use different policy criteria"
                    );
                } else {
                    criteria = Some(recorded);
                }
            }
        }
        Ok(criteria)
    }
}

/// Retains the original read-only ZIP handle for a viewer that opens individual reports.
pub struct OpenedDeploymentEvidence {
    evidence: DeploymentEvidence,
    file: Mutex<File>,
}

impl OpenedDeploymentEvidence {
    pub fn open(path: &Path, cancel: &TransferCancel) -> Result<Self> {
        ensure!(
            !cancel.is_cancelled(),
            "Stopped opening deployment evidence"
        );
        let mut bundle = SavedBundle::open(path)?;
        bundle.verify_all(Some(cancel))?;
        Ok(Self {
            evidence: bundle.evidence,
            file: Mutex::new(bundle.archive.into_inner().into_inner()),
        })
    }

    pub fn evidence(&self) -> &DeploymentEvidence {
        &self.evidence
    }

    pub fn report(&self, pane: NonZeroU64) -> Result<FolderComparisonReport> {
        let target = self.evidence.target(pane)?;
        self.with_file(|file| {
            let mut archive = ZipArchive::new(BufReader::new(file))
                .context("Reading the deployment evidence ZIP")?;
            read_verified_report(&mut archive, &self.evidence, target).map(|(_, report)| report)
        })
    }

    fn with_file<T>(&self, read: impl FnOnce(&mut File) -> Result<T>) -> Result<T> {
        let mut file = self
            .file
            .lock()
            .map_err(|_| anyhow::anyhow!("The evidence ZIP reader is unavailable"))?;
        file.rewind()?;
        read(&mut file)
    }
}

impl DeploymentEvidence {
    fn target(&self, pane: NonZeroU64) -> Result<&Target> {
        self.targets
            .iter()
            .find(|target| target.pane == pane)
            .with_context(|| format!("No evidence entry for deployment pane {pane}"))
    }
}

fn read_verified_report<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    evidence: &DeploymentEvidence,
    target: &Target,
) -> Result<(Vec<u8>, FolderComparisonReport)> {
    let report = target
        .report
        .as_ref()
        .context("No comparison was captured for this pane")?;
    let name = report_name(target.pane);
    let bytes = read_entry(archive, &name, REPORT_LIMIT.bytes, Some(report.bytes))?;
    ensure!(
        digest(&bytes) == report.sha256,
        "SHA-256 does not match for {name}"
    );
    let report = evidence
        .verify_report(target, &bytes)
        .with_context(|| format!("Checking {name}"))?;
    Ok((bytes, report))
}

pub(super) fn validate_entry<'a, R: Read + Seek>(
    archive: &'a mut ZipArchive<R>,
    name: &str,
    limit: u64,
    expected: Option<u64>,
) -> Result<zip::read::ZipFile<'a, R>> {
    let entry = archive
        .by_name(name)
        .with_context(|| format!("Opening {name}"))?;
    ensure!(
        entry.is_file()
            && !entry.is_symlink()
            && !entry.encrypted()
            && (1..=limit).contains(&entry.size())
            && expected.is_none_or(|size| entry.size() == size),
        "Invalid deployment evidence entry {name}"
    );
    Ok(entry)
}

pub(super) fn read_entry<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    name: &str,
    limit: u64,
    expected: Option<u64>,
) -> Result<Vec<u8>> {
    let entry = validate_entry(archive, name, limit, expected)?;
    let size = entry.size();
    let mut output = Vec::with_capacity(size as usize);
    entry.take(size + 1).read_to_end(&mut output)?;
    ensure!(output.len() as u64 == size, "Unexpected length for {name}");
    Ok(output)
}

/// Copy one bounded deployment payload and hash the same bytes that were written.
pub(super) fn copy_hashed(
    input: impl Read,
    mut output: impl Write,
    bytes: u64,
    limit: u64,
    cancel: &TransferCancel,
) -> Result<String> {
    ensure!(
        (1..=limit).contains(&bytes),
        "Invalid deployment input size"
    );
    let mut input = input.take(bytes + 1);
    let mut buffer = [0; 64 * 1024];
    let mut hasher = Sha256::new();
    let mut copied = 0;
    loop {
        ensure!(!cancel.is_cancelled(), "Stopped copying deployment data");
        let read = input.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        copied += read as u64;
        ensure!(
            copied <= bytes,
            "Deployment input exceeds its recorded size"
        );
        output.write_all(&buffer[..read])?;
        hasher.update(&buffer[..read]);
    }
    ensure!(
        copied == bytes,
        "Deployment input is shorter than its recorded size"
    );
    Ok(super::digest_hex(hasher))
}

fn digest(bytes: &[u8]) -> String {
    super::digest_hex(Sha256::new_with_prefix(bytes))
}

/// Verify the stored reports and their policy outcomes before summarizing the run.
pub fn summarize(path: &Path) -> Result<DeploymentEvidence> {
    let mut bundle = SavedBundle::open(path)?;
    bundle.verify_all(None)?;
    Ok(bundle.evidence)
}

/// Identify an evidence ZIP by its manifest format before opening its reports.
pub fn has_format(path: &Path) -> bool {
    let inspect = || -> Result<bool> {
        let (file, _) = SavedBundle::open_file(DeploymentInput::Selected(path))?;
        let mut archive = ZipArchive::new(BufReader::new(file))?;
        let manifest: serde_json::Value =
            serde_json::from_slice(&read_entry(&mut archive, MANIFEST, MANIFEST_LIMIT, None)?)?;
        Ok(manifest["format"].as_str() == Some(FORMAT))
    };
    inspect().unwrap_or(false)
}

/// Verify and publish one pane's original report. No archive entry supplies a local path.
pub fn extract_report(path: &Path, pane: NonZeroU64, destination: &Path) -> Result<()> {
    let mut bundle = SavedBundle::open(path)?;
    let target = bundle.evidence.target(pane)?;
    let (bytes, _) = read_verified_report(&mut bundle.archive, &bundle.evidence, target)?;
    transcript::save_with(destination, false, |output| output.write_all(&bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn altered_report_bytes_cannot_be_summarized_or_extracted() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("deployment.zip");
        let pane = NonZeroU64::new(1).unwrap();
        let bytes = b"altered";
        let evidence = DeploymentEvidence {
            format: FORMAT.into(),
            schema_version: VERSION,
            completed_unix_seconds: 2,
            status: Status::Passed,
            reference: Reference {
                path: "/baseline".into(),
                ssh_destination: None,
                saved_unix_seconds: 1,
                archive_sha256: None,
            },
            policy: "policy.json".into(),
            roster: None,
            targets: vec![Target {
                pane,
                path: "/deployment".into(),
                ssh_destination: Some("test@example:22".into()),
                connection_generation: Some(pane),
                check: Some(Check {
                    status: Status::Passed,
                    changed_path_count: 0,
                }),
                error: None,
                report: Some(ReportFile {
                    bytes: bytes.len() as u64,
                    sha256: digest(b"checked"),
                }),
            }],
        };
        let mut zip = ZipWriter::new(File::create(&path).unwrap());
        zip.start_file(MANIFEST, SimpleFileOptions::default())
            .unwrap();
        serde_json::to_writer(&mut zip, &evidence).unwrap();
        zip.start_file(report_name(pane), SimpleFileOptions::default())
            .unwrap();
        zip.write_all(bytes).unwrap();
        zip.finish().unwrap();
        assert!(
            summarize(&path)
                .err()
                .unwrap()
                .to_string()
                .contains("SHA-256")
        );
        let viewer_error = OpenedDeploymentEvidence::open(&path, &TransferCancel::default())
            .err()
            .unwrap();
        assert!(viewer_error.to_string().contains("SHA-256"));
        let output = directory.path().join("should not appear.json");
        assert!(extract_report(&path, pane, &output).is_err());
        assert!(!output.exists());
    }
}
