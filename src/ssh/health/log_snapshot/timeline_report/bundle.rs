//! A portable timeline report with verified SSH log snapshots and optional bookmarks.
use super::{MAX_REPORT_BYTES, MAX_SOURCES, Report, open_read_only};
use crate::{
    local_files::publish_new_directory,
    sftp::TransferCancel,
    ssh::health::log_snapshot::{MAX_BYTES, bookmarks, file::scan_snapshot},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{BufRead, BufReader, BufWriter, Cursor, Read, Seek, Write},
    path::{Path, PathBuf},
};

const MAGIC: &[u8] = b"w11term SSH log timeline bundle\n";
const ORIGINAL_VERSION: u8 = 1;
const BOOKMARK_VERSION: u8 = 2;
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    bookmarks: Vec<Option<u64>>,
}

impl Manifest {
    fn validate(&self) -> Result<()> {
        ensure!(
            matches!(self.version, ORIGINAL_VERSION | BOOKMARK_VERSION),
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
        if self.version == ORIGINAL_VERSION {
            ensure!(
                self.bookmarks.is_empty(),
                "The original SSH log timeline bundle format cannot contain bookmark files"
            );
        } else {
            ensure!(
                self.bookmarks.len() == self.snapshots.len()
                    && self.bookmarks.iter().any(Option::is_some)
                    && self
                        .bookmarks
                        .iter()
                        .flatten()
                        .all(|size| { (1..=bookmarks::portable::MAX_FILE_BYTES).contains(size) }),
                "Invalid bookmark layout in the SSH log timeline bundle"
            );
        }
        Ok(())
    }

    fn record_bytes(&self) -> u64 {
        self.report_bytes
            + self.snapshots.iter().sum::<u64>()
            + self.bookmarks.iter().flatten().sum::<u64>()
    }

    fn payload_bytes(&self) -> u64 {
        let record_count = 1 + self.snapshots.len() + self.bookmarks.iter().flatten().count();
        self.record_bytes() + record_count as u64 * HASH_BYTES as u64
    }

    fn bookmark_bytes(&self, index: usize) -> Option<u64> {
        self.bookmarks.get(index).copied().flatten()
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
            total: manifest.record_bytes(),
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
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub bookmark_files: Vec<RestoredBookmarks>,
}

#[derive(Serialize)]
pub struct RestoredBookmarks {
    pub snapshot: PathBuf,
    pub path: PathBuf,
    pub bookmark_count: usize,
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
    report: Report,
    cancel: &TransferCancel,
    observe: impl FnMut(Progress) -> Result<()>,
) -> Result<()> {
    pack_reporting_with_bookmarks(output, report, cancel, None, observe)
}

struct CapturedSource {
    file: File,
    bytes: u64,
    bookmarks: Option<Vec<u8>>,
}

pub fn pack_reporting_with_bookmarks(
    output: &mut impl Write,
    mut report: Report,
    cancel: &TransferCancel,
    store: Option<&bookmarks::Store>,
    mut observe: impl FnMut(Progress) -> Result<()>,
) -> Result<()> {
    report.validate()?;
    check_sources(&report)?;
    let mut snapshots = Vec::with_capacity(report.files.len());
    for (index, source) in report.files.iter().enumerate() {
        observe(Progress::Verifying {
            current: index + 1,
            total: report.files.len(),
        })?;
        let verified = report
            .verified_source(index, &source.path, cancel)
            .with_context(|| format!("Verifying timeline source index {index}"))?;
        let bookmark_file = if let Some(store) = store {
            let digest = scan_snapshot(
                &verified.file,
                0,
                || {
                    ensure!(
                        !cancel.is_cancelled(),
                        "Packing the SSH log timeline bundle was canceled"
                    );
                    Ok(())
                },
                |_| Ok(()),
            )?;
            let entries = store.open(&digest, None)?;
            if entries.is_empty() {
                None
            } else {
                ensure!(
                    entries.keys().all(|line| verified.retained.contains(line)),
                    "A bookmark for timeline source index {index} refers to an unavailable line"
                );
                let mut encoded = Vec::new();
                bookmarks::portable::write(&mut encoded, &digest, &entries)?;
                Some(encoded)
            }
        } else {
            None
        };
        snapshots.push(CapturedSource {
            bytes: verified.file.metadata()?.len(),
            file: verified.file,
            bookmarks: bookmark_file,
        });
    }

    // The internal report refers only to the fixed names carried by the bundle.
    for index in 0..snapshots.len() {
        report.set_source_path(index, snapshot_name(index));
    }
    let mut encoded = tempfile::tempfile()?;
    report.write_json(BufWriter::new(&mut encoded))?;
    let mut manifest = Manifest {
        version: ORIGINAL_VERSION,
        report_bytes: encoded.metadata()?.len(),
        snapshots: snapshots.iter().map(|source| source.bytes).collect(),
        bookmarks: Vec::new(),
    };
    if snapshots.iter().any(|source| source.bookmarks.is_some()) {
        manifest.version = BOOKMARK_VERSION;
        manifest.bookmarks = snapshots
            .iter()
            .map(|source| source.bookmarks.as_ref().map(|file| file.len() as u64))
            .collect();
    }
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
    for mut source in snapshots {
        write_record(
            &mut source.file,
            output,
            source.bytes,
            cancel,
            &mut progress,
        )?;
        if let Some(bookmarks) = source.bookmarks {
            let bytes = bookmarks.len() as u64;
            write_record(
                &mut Cursor::new(bookmarks),
                output,
                bytes,
                cancel,
                &mut progress,
            )?;
        }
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
    let mut bookmark_files = Vec::new();
    for (index, &bytes) in manifest.snapshots.iter().enumerate() {
        if index > 0 {
            progress.copying()?;
        }
        let name = snapshot_name(index);
        let staged_path = stage.path().join(&name);
        let mut snapshot = BufWriter::new(File::create_new(&staged_path)?);
        let digest = read_record(&mut input, &mut snapshot, bytes, cancel, &mut progress)
            .with_context(|| format!("Extracting timeline source index {index}"))?;
        snapshot.flush()?;
        drop(snapshot);
        progress.verifying(index + 1, total_sources)?;
        let verified = report
            .verified_source(index, &staged_path, cancel)
            .with_context(|| format!("Validating bundled timeline source index {index}"))?;
        let path = destination.join(&name);
        if let Some(bytes) = manifest.bookmark_bytes(index) {
            let mut encoded = Vec::with_capacity(bytes as usize);
            read_record(&mut input, &mut encoded, bytes, cancel, &mut progress).with_context(
                || format!("Extracting bookmarks for timeline source index {index}"),
            )?;
            let entries = bookmarks::portable::read(&encoded[..], &digest, verified.retained)
                .with_context(|| {
                    format!("Validating bookmarks for timeline source index {index}")
                })?;
            let name = name.with_extension("w11bookmarks");
            File::create_new(stage.path().join(&name))?.write_all(&encoded)?;
            bookmark_files.push(RestoredBookmarks {
                snapshot: path.clone(),
                path: destination.join(name),
                bookmark_count: entries.len(),
            });
        }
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
        bookmark_files,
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
    file: &mut (impl Read + Seek),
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
) -> Result<[u8; HASH_BYTES]> {
    let actual = copy_record(input, output, bytes, cancel, progress)?;
    let mut stored = [0; HASH_BYTES];
    input.read_exact(&mut stored)?;
    ensure!(
        actual == stored,
        "SSH log timeline bundle checksum does not match"
    );
    Ok(actual)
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
