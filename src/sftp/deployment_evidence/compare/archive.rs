use super::{OpenedComparison, Side, TransferCancel};
use crate::{
    diagnostic_text::safe_text,
    sftp::{
        deployment_evidence::{OpenedDeploymentEvidence, ZIP_LIMIT, read_entry, validate_entry},
        digest_hex, normalize_sha256,
        upload_directory::{Source, open_source},
    },
    transcript,
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{self, BufReader, Read, Write},
    path::Path,
};
use windows::Win32::Storage::FileSystem::{FILE_READ_DATA, FILE_SHARE_READ};
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

const ENTRIES: [&str; 2] = ["before.zip", "after.zip"];
const MANIFEST: &str = "manifest.json";
const FORMAT: &str = "w11term-sftp-deployment-comparison-archive";
const MANIFEST_LIMIT: u64 = 32 * 1024;
const BUNDLE_LIMIT: u64 = 2 * ZIP_LIMIT + 1024 * 1024;
const LABEL_LIMIT: usize = 4096;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    format: String,
    schema_version: u8,
    sides: [CapturedRun; 2],
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct CapturedRun {
    label: String,
    bytes: u64,
    sha256: String,
}

fn check_cancel(cancel: &TransferCancel) -> Result<()> {
    ensure!(
        !cancel.is_cancelled(),
        "Stopped processing the deployment comparison bundle"
    );
    Ok(())
}

fn checked_label(label: &str) -> Result<String> {
    let label = safe_text(label);
    ensure!(
        (1..=LABEL_LIMIT).contains(&label.len()),
        "Invalid deployment run label"
    );
    Ok(label)
}

/// Save the exact evidence archives already held by the open comparison.
pub fn save(
    comparison: &OpenedComparison,
    labels: [&str; 2],
    destination: &Path,
    cancel: &TransferCancel,
) -> Result<()> {
    crate::ssh::triage::diagnostic_destination(destination, "deployment comparison bundle")?;
    check_cancel(cancel)?;
    transcript::save_with_before_publish(
        destination,
        false,
        |output| write_bundle(comparison, labels, output, cancel).map_err(io::Error::other),
        || check_cancel(cancel),
    )
}

/// Publish the exact bytes of a verified run held by the comparison.
pub fn save_run(
    comparison: &OpenedComparison,
    side: Side,
    destination: &Path,
    cancel: &TransferCancel,
) -> Result<()> {
    crate::ssh::triage::diagnostic_destination(destination, "deployment evidence ZIP")?;
    check_cancel(cancel)?;
    transcript::save_with_before_publish(
        destination,
        false,
        |output| {
            comparison
                .source(side)
                .with_file(|file| {
                    let bytes = file.metadata()?.len();
                    copy_hashed(file, output, bytes, cancel)?;
                    Ok(())
                })
                .map_err(io::Error::other)
        },
        || check_cancel(cancel),
    )
}

fn write_bundle(
    comparison: &OpenedComparison,
    labels: [&str; 2],
    output: &mut File,
    cancel: &TransferCancel,
) -> Result<()> {
    let mut zip = ZipWriter::new(output);
    let manifest = Manifest {
        format: FORMAT.into(),
        schema_version: 1,
        sides: [
            pack_run(&mut zip, &comparison.before, ENTRIES[0], labels[0], cancel)?,
            pack_run(&mut zip, &comparison.after, ENTRIES[1], labels[1], cancel)?,
        ],
    };
    zip.start_file(
        MANIFEST,
        SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
    )?;
    serde_json::to_writer(&mut zip, &manifest)?;
    zip.finish()?;
    Ok(())
}

fn pack_run(
    zip: &mut ZipWriter<&mut File>,
    source: &OpenedDeploymentEvidence,
    entry: &str,
    label: &str,
    cancel: &TransferCancel,
) -> Result<CapturedRun> {
    let label = checked_label(label)?;
    source
        .with_file(|file| {
            let bytes = file.metadata()?.len();
            zip.start_file(
                entry,
                SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
            )?;
            let sha256 = copy_hashed(file, zip, bytes, cancel)?;
            Ok(CapturedRun {
                label,
                bytes,
                sha256,
            })
        })
        .with_context(|| format!("Packing {entry}"))
}

/// Verify and reopen both embedded evidence archives without the source files.
pub fn open(path: &Path, cancel: &TransferCancel) -> Result<(OpenedComparison, [String; 2])> {
    check_cancel(cancel)?;
    let Source::File(file, size) = open_source(path, FILE_READ_DATA, FILE_SHARE_READ)? else {
        bail!("Choose a regular deployment comparison bundle");
    };
    ensure!(
        size <= BUNDLE_LIMIT,
        "The deployment comparison bundle exceeds its size limit"
    );
    let mut zip =
        ZipArchive::new(BufReader::new(file)).context("Reading the comparison bundle ZIP")?;
    ensure!(
        zip.len() == 3 && !zip.has_duplicate_names() && !zip.has_overlapping_entries()?,
        "The comparison bundle must contain exactly two evidence ZIPs and a manifest"
    );
    let manifest: Manifest =
        serde_json::from_slice(&read_entry(&mut zip, MANIFEST, MANIFEST_LIMIT, None)?)
            .context("Reading the deployment comparison bundle manifest")?;
    ensure!(
        manifest.format == FORMAT && manifest.schema_version == 1,
        "Unsupported deployment comparison bundle format or version"
    );
    let staging = tempfile::Builder::new()
        .prefix("w11term-deployment-pair-")
        .tempdir()
        .context("Creating temporary deployment comparison storage")?;
    let [before, after] = ENTRIES.map(|entry| staging.path().join(entry));
    let [before_run, after_run] = manifest.sides;
    let labels = [
        unpack_run(&mut zip, ENTRIES[0], &before, before_run, cancel)?,
        unpack_run(&mut zip, ENTRIES[1], &after, after_run, cancel)?,
    ];
    let mut comparison = OpenedComparison::open(&before, &after, cancel)?;
    comparison.keep_temporary(Some(staging));
    Ok((comparison, labels))
}

fn unpack_run(
    zip: &mut ZipArchive<BufReader<File>>,
    entry: &str,
    destination: &Path,
    side: CapturedRun,
    cancel: &TransferCancel,
) -> Result<String> {
    let label = checked_label(&side.label)?;
    ensure!(
        normalize_sha256(&side.sha256)? == side.sha256,
        "Invalid SHA-256 for {entry}"
    );
    let input = validate_entry(zip, entry, ZIP_LIMIT, Some(side.bytes))?;
    let output = File::create_new(destination)?;
    let found = copy_hashed(input, output, side.bytes, cancel)?;
    ensure!(found == side.sha256, "SHA-256 differs for {entry}");
    Ok(label)
}

fn copy_hashed(
    input: impl Read,
    mut output: impl Write,
    bytes: u64,
    cancel: &TransferCancel,
) -> Result<String> {
    ensure!(
        (1..=ZIP_LIMIT).contains(&bytes),
        "Invalid deployment evidence ZIP size"
    );
    let mut input = input.take(bytes + 1);
    let mut buffer = [0; 64 * 1024];
    let mut digest = Sha256::new();
    let mut copied = 0;
    loop {
        check_cancel(cancel)?;
        let read = input.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        copied += read as u64;
        ensure!(
            copied <= bytes,
            "Deployment evidence ZIP exceeds its recorded size"
        );
        output.write_all(&buffer[..read])?;
        digest.update(&buffer[..read]);
    }
    ensure!(
        copied == bytes,
        "Deployment evidence ZIP is shorter than its recorded size"
    );
    Ok(digest_hex(digest))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sftp::deployment_evidence::Export;
    use serde_json::json;
    use std::fs;

    fn capture(path: &Path, label: &str) {
        let batch = json!({
            "format": "w11term-sftp-deployment-batch",
            "schema_version": 1,
            "status": "inconclusive",
            "reference": {"path": "/baseline", "saved_unix_seconds": 1},
            "policy": label,
            "targets": [{"pane": 1, "path": "/deployment", "error": "Unavailable"}],
        });
        Export::new(path.to_owned())
            .unwrap()
            .publish(&batch, &TransferCancel::default())
            .unwrap();
    }

    #[test]
    fn exports_the_locked_run_bytes_and_reopens_independently() {
        let local = tempfile::tempdir().unwrap();
        let before = local.path().join("first.zip");
        let after = local.path().join("second.zip");
        capture(&before, "first.json");
        capture(&after, "second.json");
        let original = [&before, &after].map(|path| fs::read(path).unwrap());
        let cancel = TransferCancel::default();
        let opened = OpenedComparison::open(&before, &after, &cancel).unwrap();
        let bundle = local.path().join("comparison.w11deployment");
        save(&opened, ["Earlier run", "Later run"], &bundle, &cancel).unwrap();
        assert!(save(&opened, ["Earlier run", "Later run"], &bundle, &cancel).is_err());
        drop(opened);
        fs::remove_file(before).unwrap();
        fs::remove_file(after).unwrap();
        let (reopened, labels) = open(&bundle, &cancel).unwrap();
        assert_eq!(labels, ["Earlier run", "Later run"]);
        assert_eq!(reopened.comparison.before.policy, "first.json");
        assert_eq!(reopened.comparison.after.policy, "second.json");
        let restored = [Side::Before, Side::After].map(|side| {
            let output = local.path().join(format!("restored-{}.zip", side.label()));
            save_run(&reopened, side, &output, &cancel).unwrap();
            output
        });
        assert!(save_run(&reopened, Side::After, &restored[0], &cancel).is_err());
        assert_eq!(restored.map(|path| fs::read(path).unwrap()), original);

        let cancelled = local.path().join("cancelled.zip");
        cancel.cancel();
        assert!(save_run(&reopened, Side::Before, &cancelled, &cancel).is_err());
        assert!(!cancelled.exists());
    }

    #[test]
    fn rejects_a_replacement_zip_with_a_valid_outer_crc() {
        let local = tempfile::tempdir().unwrap();
        let evidence = local.path().join("evidence.zip");
        capture(&evidence, "policy.json");
        let bytes = fs::read(&evidence).unwrap();
        let bundle = local.path().join("modified.w11deployment");
        let manifest = Manifest {
            format: FORMAT.into(),
            schema_version: 1,
            sides: [
                CapturedRun {
                    label: "Before".into(),
                    bytes: bytes.len() as u64,
                    sha256: digest_hex(Sha256::new_with_prefix(&bytes)),
                },
                CapturedRun {
                    label: "After".into(),
                    bytes: bytes.len() as u64,
                    sha256: "0".repeat(64),
                },
            ],
        };
        let mut zip = ZipWriter::new(File::create_new(&bundle).unwrap());
        for entry in ENTRIES {
            zip.start_file(entry, SimpleFileOptions::default()).unwrap();
            zip.write_all(&bytes).unwrap();
        }
        zip.start_file(MANIFEST, SimpleFileOptions::default())
            .unwrap();
        serde_json::to_writer(&mut zip, &manifest).unwrap();
        drop(zip.finish().unwrap());
        let error = open(&bundle, &TransferCancel::default()).err().unwrap();
        assert!(format!("{error:#}").contains("SHA-256 differs for after.zip"));
    }
}
