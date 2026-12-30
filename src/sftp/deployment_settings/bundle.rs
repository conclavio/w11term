//! Portable local inputs for a deployment check. Bundle paths are fixed by the format.
use super::{
    DeploymentCheckInputs, DeploymentCheckSettings, DeploymentInput,
    DeploymentSettingsVerification, EarlierEvidence, open_referenced,
};
use crate::{
    local_files::publish_new_directory,
    sftp::{
        FolderInventory, TransferCancel,
        deployment_evidence::{ZIP_LIMIT, copy_hashed, read_entry, validate_entry},
        folder_check::MAX_POLICY_BYTES,
        folder_comparison::REFERENCE_LIMIT,
        normalize_sha256,
        upload_directory::{Source, open_source},
    },
    ssh::triage::diagnostic_destination,
    transcript,
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{self, BufReader, Write},
    path::{Path, PathBuf},
};
use windows::Win32::Storage::FileSystem::{FILE_READ_DATA, FILE_SHARE_READ};
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

mod compare;
pub use compare::{
    BaselineChanges, BaselinePathChange, BaselineSha256Change, Comparison, EarlierChange,
    PolicyAssessment, PolicyAssessmentStatus, PolicyChanges, PolicyFinding, ValueChange, compare,
};

const FORMAT: &str = "w11term-sftp-deployment-settings-bundle";
const VERSION: u8 = 1;
const MANIFEST: &str = "manifest.json";
const MANIFEST_LIMIT: u64 = 32 * 1024;
const BUNDLE_LIMIT: u64 = REFERENCE_LIMIT.bytes + MAX_POLICY_BYTES + ZIP_LIMIT + 1024 * 1024;
const BASELINE: &str = "baseline.w11folder";
const POLICY: &str = "policy.json";
const EARLIER: &str = "earlier.zip";
const SETTINGS: &str = "deployment-settings.json";
const STAGING_PREFIX: &str = ".w11term-rollout-";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    format: String,
    schema_version: u8,
    current_root: String,
    timeout_seconds: u64,
    baseline: Payload,
    policy: Payload,
    #[serde(skip_serializing_if = "Option::is_none")]
    earlier: Option<Payload>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Payload {
    bytes: u64,
    sha256: String,
}

impl Manifest {
    fn input_digests(&self) -> InputDigests {
        InputDigests {
            baseline: self.baseline.sha256.clone(),
            policy: self.policy.sha256.clone(),
            earlier_evidence: self.earlier.as_ref().map(|earlier| earlier.sha256.clone()),
        }
    }

    fn settings(&self, directory: &Path) -> DeploymentCheckSettings {
        DeploymentCheckSettings {
            reference_file: directory.join(BASELINE),
            policy_file: directory.join(POLICY),
            current_root: self.current_root.clone(),
            timeout_seconds: self.timeout_seconds,
            earlier_evidence: self
                .earlier
                .as_ref()
                .map(|payload| EarlierEvidence::Pinned {
                    path: directory.join(EARLIER),
                    sha256: payload.sha256.clone(),
                }),
        }
    }

    fn payloads(&self) -> impl Iterator<Item = (&'static str, &Payload, u64)> {
        [
            (BASELINE, &self.baseline, REFERENCE_LIMIT.bytes),
            (POLICY, &self.policy, MAX_POLICY_BYTES),
        ]
        .into_iter()
        .chain(
            self.earlier
                .as_ref()
                .map(|payload| (EARLIER, payload, ZIP_LIMIT)),
        )
    }
}

#[derive(Serialize)]
pub struct Restored {
    pub directory: PathBuf,
    pub settings: PathBuf,
    pub check: DeploymentSettingsVerification,
    #[serde(skip)]
    pub options: DeploymentCheckSettings,
}

#[derive(Serialize)]
pub struct Inspection {
    pub current_root: String,
    pub timeout_seconds: u64,
    pub sha256: InputDigests,
    pub check: DeploymentSettingsVerification,
}

#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct InputDigests {
    pub baseline: String,
    pub policy: String,
    pub earlier_evidence: Option<String>,
}

/// Settings and verified payloads that the user reviewed.
pub struct ReviewedInputs {
    current_root: String,
    timeout_seconds: u64,
    sha256: InputDigests,
}

impl Inspection {
    pub fn reviewed_inputs(&self) -> ReviewedInputs {
        ReviewedInputs {
            current_root: self.current_root.clone(),
            timeout_seconds: self.timeout_seconds,
            sha256: self.sha256.clone(),
        }
    }
}

/// Holds staged local inputs for as long as a live deployment check needs them.
#[derive(Debug)]
pub struct Prepared {
    // Windows must close the locked files before removing their directory.
    _input_locks: Vec<File>,
    stage: tempfile::TempDir,
    settings: DeploymentCheckSettings,
    original_reference: Option<PathBuf>,
    original_policy: Option<PathBuf>,
}

impl Prepared {
    pub fn options(&self) -> &DeploymentCheckSettings {
        &self.settings
    }

    pub fn original_reference(&self) -> Option<&Path> {
        self.original_reference.as_deref()
    }

    pub fn original_policy(&self) -> Option<&Path> {
        self.original_policy.as_deref()
    }

    pub fn redact_staging_path(&self, error: &str) -> String {
        let mut error = error.to_owned();
        for (staged, original) in [
            (&self.settings.reference_file, self.original_reference()),
            (&self.settings.policy_file, self.original_policy()),
        ] {
            if let Some(original) = original {
                error = error.replace(
                    staged.to_string_lossy().as_ref(),
                    original.to_string_lossy().as_ref(),
                );
            }
        }
        error.replace(
            self.stage.path().to_string_lossy().as_ref(),
            "temporary deployment settings",
        )
    }
}

struct Verified {
    stage: tempfile::TempDir,
    manifest: Manifest,
    check: DeploymentSettingsVerification,
    inventory: FolderInventory,
}

fn active(cancel: &TransferCancel) -> Result<()> {
    ensure!(
        !cancel.is_cancelled(),
        "Stopped processing the deployment settings bundle"
    );
    Ok(())
}

fn open_file(path: &Path) -> Result<(File, u64)> {
    let Source::File(file, bytes) = open_source(path, FILE_READ_DATA, FILE_SHARE_READ)
        .with_context(|| format!("Opening {}", path.display()))?
    else {
        bail!("Choose a regular file at {}", path.display());
    };
    Ok((file, bytes))
}

fn stage_input(
    source: DeploymentInput<&Path>,
    destination: &Path,
    limit: u64,
    cancel: &TransferCancel,
) -> Result<Payload> {
    let (input, bytes) = match source {
        DeploymentInput::Selected(path) => open_file(path)?,
        DeploymentInput::Referenced(path) => {
            let file = open_referenced(path)?;
            let size = file.metadata()?.len();
            (file, size)
        }
    };
    let output = File::create_new(destination)?;
    let path = source.into_inner();
    let sha256 = copy_hashed(input, output, bytes, limit, cancel)
        .with_context(|| format!("Copying {}", path.display()))?;
    Ok(Payload { bytes, sha256 })
}

/// Snapshot, verify, and bundle the inputs referenced by a saved deployment check.
pub fn pack(
    settings: &DeploymentCheckSettings,
    destination: &Path,
    cancel: &TransferCancel,
) -> Result<DeploymentSettingsVerification> {
    pack_inputs(&settings.clone().into_inputs(true), destination, cancel)
}

/// Snapshot, verify, and bundle the exact files used for a deployment check.
pub fn pack_inputs(
    settings: &DeploymentCheckInputs,
    destination: &Path,
    cancel: &TransferCancel,
) -> Result<DeploymentSettingsVerification> {
    let parent = diagnostic_destination(destination, "deployment settings bundle")?;
    settings.validate()?;
    active(cancel)?;
    let stage = tempfile::Builder::new()
        .prefix(STAGING_PREFIX)
        .tempdir_in(parent)?;
    let directory = stage.path();
    let baseline = stage_input(
        settings.reference_file.as_ref().map(PathBuf::as_path),
        &directory.join(BASELINE),
        REFERENCE_LIMIT.bytes,
        cancel,
    )?;
    let policy = stage_input(
        settings.policy_file.as_ref().map(PathBuf::as_path),
        &directory.join(POLICY),
        MAX_POLICY_BYTES,
        cancel,
    )?;
    let earlier = settings
        .earlier_evidence
        .as_ref()
        .map(|evidence| -> Result<_> {
            let payload = stage_input(
                evidence.as_ref().map(EarlierEvidence::path),
                &directory.join(EARLIER),
                ZIP_LIMIT,
                cancel,
            )?;
            if let EarlierEvidence::Pinned { sha256, .. } = evidence.value() {
                ensure!(
                    payload.sha256 == *sha256,
                    "Earlier deployment evidence SHA-256 differs from the saved settings"
                );
            }
            Ok(payload)
        })
        .transpose()?;
    let manifest = Manifest {
        format: FORMAT.into(),
        schema_version: VERSION,
        current_root: settings.current_root.clone(),
        timeout_seconds: settings.timeout_seconds,
        baseline,
        policy,
        earlier,
    };
    let check = manifest
        .settings(directory)
        .into_inputs(false)
        .verify(cancel)?;
    transcript::save_with_before_publish(
        destination,
        false,
        |output| write_bundle(output, directory, &manifest, cancel).map_err(io::Error::other),
        || active(cancel),
    )?;
    Ok(check)
}

fn write_bundle(
    output: &mut File,
    directory: &Path,
    manifest: &Manifest,
    cancel: &TransferCancel,
) -> Result<()> {
    let mut zip = ZipWriter::new(output);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    for (name, payload, limit) in manifest.payloads() {
        let (input, bytes) = open_file(&directory.join(name))?;
        ensure!(
            bytes == payload.bytes,
            "Staged bundle input {name} changed size"
        );
        zip.start_file(name, options)?;
        let found = copy_hashed(input, &mut zip, bytes, limit, cancel)?;
        ensure!(
            found == payload.sha256,
            "Staged bundle input {name} changed SHA-256"
        );
    }
    let content = serde_json::to_vec(manifest)?;
    ensure!(
        content.len() as u64 <= MANIFEST_LIMIT,
        "Deployment settings bundle manifest is too large"
    );
    zip.start_file(MANIFEST, options)?;
    zip.write_all(&content)?;
    zip.finish()?;
    Ok(())
}

/// Verify the package and its inputs using temporary storage.
pub fn inspect(bundle: &Path, cancel: &TransferCancel) -> Result<Inspection> {
    inspect_with_inventory(bundle, cancel).map(|(inspection, _)| inspection)
}

fn inspect_with_inventory(
    bundle: &Path,
    cancel: &TransferCancel,
) -> Result<(Inspection, FolderInventory)> {
    let Verified {
        manifest,
        check,
        inventory,
        ..
    } = verify_archive(bundle, None, cancel)?;
    let sha256 = manifest.input_digests();
    Ok((
        Inspection {
            current_root: manifest.current_root,
            timeout_seconds: manifest.timeout_seconds,
            sha256,
            check,
        },
        inventory,
    ))
}

/// Verify the package, keeping its temporary inputs available to a local control client.
pub fn prepare(bundle: &Path, cancel: &TransferCancel) -> Result<Prepared> {
    let Verified {
        stage, manifest, ..
    } = verify_archive(bundle, None, cancel)?;
    let settings = manifest.settings(stage.path());
    Ok(Prepared {
        _input_locks: Vec::new(),
        stage,
        settings,
        original_reference: None,
        original_policy: None,
    })
}

/// Stage referenced baseline/policy bytes for a live check across the local control pipe.
/// The caller retains the earlier evidence's origin and opens it locally.
pub fn prepare_inputs(inputs: &DeploymentCheckInputs, cancel: &TransferCancel) -> Result<Prepared> {
    inputs.validate()?;
    active(cancel)?;
    let stage = tempfile::Builder::new().prefix(STAGING_PREFIX).tempdir()?;
    let mut locks = Vec::new();
    let mut settings = inputs.clone().into_settings();
    let original_reference = if inputs.reference_file.is_referenced() {
        let path = stage_control_input(
            &settings.reference_file,
            &stage.path().join("baseline"),
            REFERENCE_LIMIT.bytes,
            cancel,
            &mut locks,
        )?;
        Some(std::mem::replace(&mut settings.reference_file, path))
    } else {
        None
    };
    let original_policy = if inputs.policy_file.is_referenced() {
        let path = stage_control_input(
            &settings.policy_file,
            &stage.path().join("policy"),
            MAX_POLICY_BYTES,
            cancel,
            &mut locks,
        )?;
        Some(std::mem::replace(&mut settings.policy_file, path))
    } else {
        None
    };
    Ok(Prepared {
        _input_locks: locks,
        stage,
        settings,
        original_reference,
        original_policy,
    })
}

fn stage_control_input(
    source: &Path,
    directory: &Path,
    limit: u64,
    cancel: &TransferCancel,
    locks: &mut Vec<File>,
) -> Result<PathBuf> {
    let name = source.file_name().context("Choose a file for deployment")?;
    std::fs::create_dir(directory)?;
    let destination = directory.join(name);
    stage_input(
        DeploymentInput::Referenced(source),
        &destination,
        limit,
        cancel,
    )?;
    // Keep another process from replacing the staged file while the GUI uses it.
    let Source::File(file, _) = open_source(&destination, FILE_READ_DATA, FILE_SHARE_READ)
        .with_context(|| format!("Locking the deployment input from {}", source.display()))?
    else {
        bail!(
            "Staged deployment input is no longer a regular file: {}",
            source.display()
        );
    };
    locks.push(file);
    Ok(destination)
}

fn verify_archive(
    bundle: &Path,
    parent: Option<&Path>,
    cancel: &TransferCancel,
) -> Result<Verified> {
    active(cancel)?;
    let (file, bytes) = open_file(bundle)?;
    ensure!(
        bytes <= BUNDLE_LIMIT,
        "The deployment settings bundle exceeds its size limit"
    );
    let mut zip = ZipArchive::new(BufReader::new(file))
        .context("Reading the deployment settings bundle ZIP")?;
    ensure!(
        (3..=4).contains(&zip.len())
            && !zip.has_duplicate_names()
            && !zip.has_overlapping_entries()?,
        "Invalid deployment settings bundle members"
    );
    let manifest: Manifest =
        serde_json::from_slice(&read_entry(&mut zip, MANIFEST, MANIFEST_LIMIT, None)?)
            .context("Reading the deployment settings bundle manifest")?;
    ensure!(
        manifest.format == FORMAT && manifest.schema_version == VERSION,
        "Unsupported deployment settings bundle format or version"
    );
    ensure!(
        zip.len() == 1 + manifest.payloads().count(),
        "Members differ from the deployment settings bundle manifest"
    );

    let mut builder = tempfile::Builder::new();
    builder.prefix(STAGING_PREFIX);
    let stage = match parent {
        Some(parent) => builder.tempdir_in(parent)?,
        None => builder.tempdir()?,
    };
    let directory = stage.path();
    let settings = manifest.settings(directory);
    settings.validate()?;
    for (name, payload, limit) in manifest.payloads() {
        ensure!(
            normalize_sha256(&payload.sha256)? == payload.sha256,
            "Invalid SHA-256 for {name}"
        );
        let input = validate_entry(&mut zip, name, limit, Some(payload.bytes))?;
        let mut output = File::create_new(directory.join(name))?;
        let found = copy_hashed(input, &mut output, payload.bytes, limit, cancel)
            .with_context(|| format!("Restoring {name}"))?;
        ensure!(found == payload.sha256, "SHA-256 differs for {name}");
        if parent.is_some() {
            output.sync_all()?;
        }
    }
    let (check, inventory) = settings.into_inputs(false).verify_with_inventory(cancel)?;
    Ok(Verified {
        stage,
        manifest,
        check,
        inventory,
    })
}

/// Verify a portable bundle before publishing a fresh folder of ready-to-load local inputs.
pub fn unpack(bundle: &Path, destination: &Path, cancel: &TransferCancel) -> Result<Restored> {
    unpack_verified(bundle, destination, None, cancel)
}

/// Restore the reviewed settings and payloads, requiring a fresh verification before publishing.
pub fn unpack_reviewed(
    bundle: &Path,
    destination: &Path,
    reviewed: &ReviewedInputs,
    cancel: &TransferCancel,
) -> Result<Restored> {
    unpack_verified(bundle, destination, Some(reviewed), cancel)
}

fn unpack_verified(
    bundle: &Path,
    destination: &Path,
    reviewed: Option<&ReviewedInputs>,
    cancel: &TransferCancel,
) -> Result<Restored> {
    let parent = diagnostic_destination(destination, "deployment settings folder")?;
    let Verified {
        stage,
        manifest,
        check,
        ..
    } = verify_archive(bundle, Some(parent), cancel)?;
    ensure!(
        reviewed.is_none_or(|reviewed| {
            reviewed.current_root == manifest.current_root
                && reviewed.timeout_seconds == manifest.timeout_seconds
                && reviewed.sha256 == manifest.input_digests()
        }),
        "The settings package changed since it was reviewed. Reopen the package to review its current contents."
    );
    let directory = stage.path();
    let settings = manifest.settings(directory);
    settings.write_file(
        &directory.join(SETTINGS),
        directory,
        settings.earlier_evidence.clone(),
    )?;
    active(cancel)?;
    publish_new_directory(directory, destination, || cancel.is_cancelled()).with_context(|| {
        format!(
            "Publishing deployment settings in {}",
            destination.display()
        )
    })?;
    let _ = stage.keep();
    Ok(Restored {
        directory: destination.to_owned(),
        settings: destination.join(SETTINGS),
        check,
        options: manifest.settings(destination),
    })
}
