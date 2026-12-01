//! A portable timeline report followed by its verified SSH log snapshots.
use super::{MAX_REPORT_BYTES, MAX_SOURCES, Report, open_read_only};
use crate::{
    local_files::publish_new_directory, sftp::TransferCancel, ssh::health::log_snapshot::MAX_BYTES,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{BufRead, BufReader, BufWriter, Read, Seek, Write},
    path::{Path, PathBuf},
};

const MAGIC: &[u8] = b"w11term SSH log timeline bundle\n";
const VERSION: u8 = 1;
const HEADER_LIMIT: u64 = 4096;
const HASH_BYTES: usize = 32;
const REPORT_NAME: &str = "timeline.w11timeline";
const STAGING_PREFIX: &str = ".w11term-log-timeline-";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u8,
    report_bytes: u64,
    snapshots: Vec<u64>,
}

impl Manifest {
    fn validate(&self) -> Result<()> {
        ensure!(
            self.version == VERSION,
            "Unsupported SSH log timeline bundle version"
        );
        ensure!(
            (1..=MAX_REPORT_BYTES).contains(&self.report_bytes),
            "The bundled timeline report is empty or exceeds its size limit"
        );
        ensure!(
            (1..=MAX_SOURCES).contains(&self.snapshots.len()),
            "Invalid SSH log timeline bundle source count"
        );
        ensure!(
            self.snapshots
                .iter()
                .all(|size| (1..=MAX_BYTES).contains(size)),
            "A bundled SSH log snapshot is empty or exceeds its size limit"
        );
        Ok(())
    }

    fn payload_bytes(&self) -> u64 {
        self.report_bytes
            + self.snapshots.iter().sum::<u64>()
            + (self.snapshots.len() as u64 + 1) * HASH_BYTES as u64
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    Verifying { current: usize, total: usize },
    Copying { percent: u8 },
    Publishing,
}

type Observer<'a> = &'a mut dyn FnMut(Progress) -> Result<()>;

struct CopyProgress<'a> {
    observe: Observer<'a>,
    copied: u64,
    total: u64,
    percent: u8,
}

impl<'a> CopyProgress<'a> {
    fn start(observe: Observer<'a>, manifest: &Manifest) -> Result<Self> {
        (observe)(Progress::Copying { percent: 0 })?;
        Ok(Self {
            observe,
            copied: 0,
            total: manifest.report_bytes + manifest.snapshots.iter().sum::<u64>(),
            percent: 0,
        })
    }

    fn copied(&mut self, bytes: usize) -> Result<()> {
        self.copied += bytes as u64;
        let percent = (self.copied * 100 / self.total) as u8;
        if percent != self.percent {
            self.percent = percent;
            (self.observe)(Progress::Copying { percent })?;
        }
        Ok(())
    }

    fn copying(&mut self) -> Result<()> {
        (self.observe)(Progress::Copying {
            percent: self.percent,
        })
    }

    fn verifying(&mut self, current: usize, total: usize) -> Result<()> {
        (self.observe)(Progress::Verifying { current, total })
    }
}

#[derive(Serialize)]
pub struct Unpacked {
    directory: PathBuf,
    pub report: PathBuf,
    sources: Vec<PathBuf>,
}

fn snapshot_name(index: usize) -> PathBuf {
    PathBuf::from(format!("snapshot-{:02}.txt", index + 1))
}

pub fn can_pack(report: &Report) -> bool {
    !report.files.is_empty()
        && report.failed_files == 0
        && (0..report.files.len()).all(|index| report.can_relink(index))
}

fn check_sources(report: &Report) -> Result<()> {
    ensure!(
        can_pack(report),
        "A portable timeline needs all original snapshots with recorded source information"
    );
    Ok(())
}

/// Packages the exact snapshot bytes read from the verified file handles.
pub fn pack(output: &mut impl Write, report: Report, cancel: &TransferCancel) -> Result<()> {
    pack_reporting(output, report, cancel, |_| Ok(()))
}

pub fn pack_reporting(
    output: &mut impl Write,
    mut report: Report,
    cancel: &TransferCancel,
    mut observe: impl FnMut(Progress) -> Result<()>,
) -> Result<()> {
    report.validate()?;
    check_sources(&report)?;
    let mut snapshots = Vec::with_capacity(report.files.len());
    let mut sizes = Vec::with_capacity(report.files.len());
    for (index, source) in report.files.iter().enumerate() {
        observe(Progress::Verifying {
            current: index + 1,
            total: report.files.len(),
        })?;
        let file = report
            .verified_source(index, &source.path, cancel)
            .with_context(|| format!("Verifying timeline source index {index}"))?;
        sizes.push(file.metadata()?.len());
        snapshots.push(file);
    }

    // The internal report refers only to the fixed names carried by the bundle.
    for index in 0..snapshots.len() {
        report.set_source_path(index, snapshot_name(index));
    }
    let mut encoded = tempfile::tempfile()?;
    report.write_json(BufWriter::new(&mut encoded))?;
    let manifest = Manifest {
        version: VERSION,
        report_bytes: encoded.metadata()?.len(),
        snapshots: sizes,
    };
    manifest.validate()?;
    output.write_all(MAGIC)?;
    serde_json::to_writer(&mut *output, &manifest)?;
    writeln!(output)?;
    let mut progress = CopyProgress::start(&mut observe, &manifest)?;
    write_record(
        &mut encoded,
        output,
        manifest.report_bytes,
        cancel,
        &mut progress,
    )?;
    for (file, bytes) in snapshots.iter_mut().zip(manifest.snapshots) {
        write_record(file, output, bytes, cancel, &mut progress)?;
    }
    ensure!(
        !cancel.is_cancelled(),
        "Packing the SSH log timeline bundle was canceled"
    );
    output.flush()?;
    observe(Progress::Publishing)?;
    Ok(())
}

/// Restores a timeline and its snapshots in a new folder on the destination volume.
pub fn unpack(bundle: &Path, destination: &Path, cancel: &TransferCancel) -> Result<Unpacked> {
    ensure!(
        destination.is_absolute() && destination.file_name().is_some(),
        "Choose an absolute path for a new timeline bundle folder"
    );
    let parent = destination
        .parent()
        .context("The timeline bundle folder has no parent")?;
    ensure!(
        !destination.try_exists()?,
        "The timeline bundle destination already exists"
    );
    unpack_into(bundle, parent, Some(destination), cancel, &mut |_| Ok(()))
}

/// Restores into a fresh folder beneath the selected parent.
pub fn unpack_in_parent_reporting(
    bundle: &Path,
    parent: &Path,
    cancel: &TransferCancel,
    mut observe: impl FnMut(Progress) -> Result<()>,
) -> Result<Unpacked> {
    ensure!(
        parent.is_absolute(),
        "Choose an absolute parent folder for the SSH log timeline"
    );
    unpack_into(bundle, parent, None, cancel, &mut observe)
}

fn unpack_into(
    bundle: &Path,
    parent: &Path,
    destination: Option<&Path>,
    cancel: &TransferCancel,
    observe: Observer<'_>,
) -> Result<Unpacked> {
    ensure!(
        parent.is_dir(),
        "The timeline bundle folder's parent directory does not exist"
    );
    let archive = open_read_only(bundle).context("Opening the SSH log timeline bundle")?;
    let metadata = archive.metadata()?;
    ensure!(
        metadata.is_file(),
        "Choose a regular SSH log timeline bundle file"
    );
    let mut input = BufReader::new(archive);
    let manifest = read_manifest(&mut input, metadata.len())?;

    let stage = tempfile::Builder::new()
        .prefix(STAGING_PREFIX)
        .tempdir_in(parent)?;
    let destination = match destination {
        Some(path) => path.to_owned(),
        None => {
            let suffix = stage
                .path()
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| name.strip_prefix(STAGING_PREFIX))
                .context("Naming the restored SSH log timeline folder")?;
            parent.join(format!("ssh-log-timeline-{suffix}"))
        }
    };
    let mut progress = CopyProgress::start(observe, &manifest)?;
    let mut report = {
        let mut encoded = tempfile::tempfile_in(stage.path())?;
        read_record(
            &mut input,
            &mut encoded,
            manifest.report_bytes,
            cancel,
            &mut progress,
        )
        .context("Reading the bundled timeline report")?;
        encoded.rewind()?;
        Report::read_json(BufReader::new(encoded))?
    };
    report.validate_content()?;
    check_sources(&report)?;
    ensure!(
        report.files.len() == manifest.snapshots.len()
            && report
                .files
                .iter()
                .enumerate()
                .all(|(index, source)| source.path == snapshot_name(index)),
        "Invalid source layout in the bundled timeline report"
    );

    let total_sources = manifest.snapshots.len();
    let mut sources = Vec::with_capacity(total_sources);
    for (index, bytes) in manifest.snapshots.into_iter().enumerate() {
        if index > 0 {
            progress.copying()?;
        }
        let name = snapshot_name(index);
        let staged_path = stage.path().join(&name);
        let mut snapshot = BufWriter::new(File::create_new(&staged_path)?);
        read_record(&mut input, &mut snapshot, bytes, cancel, &mut progress)
            .with_context(|| format!("Extracting timeline source index {index}"))?;
        snapshot.flush()?;
        drop(snapshot);
        progress.verifying(index + 1, total_sources)?;
        report
            .verified_source(index, &staged_path, cancel)
            .with_context(|| format!("Validating bundled timeline source index {index}"))?;
        let path = destination.join(name);
        report.set_source_path(index, path.clone());
        sources.push(path);
    }
    let report_path = stage.path().join(REPORT_NAME);
    report.write(BufWriter::new(File::create_new(&report_path)?))?;
    ensure!(
        report_path.metadata()?.len() <= MAX_REPORT_BYTES,
        "The restored timeline report exceeds its size limit"
    );
    ensure!(
        !cancel.is_cancelled(),
        "Unpacking the SSH log timeline bundle was canceled"
    );
    observe(Progress::Publishing)?;
    publish_new_directory(stage.path(), &destination).with_context(|| {
        format!(
            "Publishing the SSH log timeline in {}",
            destination.display()
        )
    })?;
    let _ = stage.keep();
    Ok(Unpacked {
        report: destination.join(REPORT_NAME),
        directory: destination,
        sources,
    })
}

fn read_manifest(input: &mut impl BufRead, length: u64) -> Result<Manifest> {
    let mut prefix = [0; MAGIC.len()];
    input
        .read_exact(&mut prefix)
        .context("Reading the SSH log timeline bundle header")?;
    ensure!(prefix == MAGIC, "Choose a saved SSH log timeline bundle");
    let mut line = Vec::new();
    input.take(HEADER_LIMIT).read_until(b'\n', &mut line)?;
    ensure!(
        line.last() == Some(&b'\n'),
        "Invalid SSH log timeline bundle header"
    );
    let manifest: Manifest =
        serde_json::from_slice(&line).context("Reading the SSH log timeline bundle manifest")?;
    manifest.validate()?;
    ensure!(
        length == MAGIC.len() as u64 + line.len() as u64 + manifest.payload_bytes(),
        "SSH log timeline bundle length does not match its manifest"
    );
    Ok(manifest)
}

fn write_record(
    file: &mut File,
    output: &mut impl Write,
    bytes: u64,
    cancel: &TransferCancel,
    progress: &mut CopyProgress<'_>,
) -> Result<()> {
    file.rewind()?;
    let digest = copy_record(file, output, bytes, cancel, progress)?;
    output.write_all(&digest)?;
    Ok(())
}

fn read_record(
    input: &mut impl Read,
    output: &mut impl Write,
    bytes: u64,
    cancel: &TransferCancel,
    progress: &mut CopyProgress<'_>,
) -> Result<()> {
    let actual = copy_record(input, output, bytes, cancel, progress)?;
    let mut stored = [0; HASH_BYTES];
    input.read_exact(&mut stored)?;
    ensure!(
        actual == stored,
        "SSH log timeline bundle checksum does not match"
    );
    Ok(())
}

fn copy_record(
    input: &mut impl Read,
    output: &mut impl Write,
    mut remaining: u64,
    cancel: &TransferCancel,
    progress: &mut CopyProgress<'_>,
) -> Result<[u8; HASH_BYTES]> {
    let mut hash = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    while remaining > 0 {
        ensure!(
            !cancel.is_cancelled(),
            "Copying the SSH log timeline bundle was canceled"
        );
        let size = remaining.min(buffer.len() as u64) as usize;
        let chunk = &mut buffer[..size];
        input.read_exact(chunk)?;
        output.write_all(chunk)?;
        hash.update(chunk);
        remaining -= size as u64;
        progress.copied(size)?;
    }
    Ok(hash.finalize().into())
}
