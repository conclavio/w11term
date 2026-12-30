//! Portable evidence for one recorded OOM increase.

use super::{SavedHistory, SavedOomIncrease, oom::select_increase, read_history};
use crate::{
    diagnostic_text::{safe_text, ssh_endpoint},
    local_files::publish_new_directory,
    sftp::TransferCancel,
    ssh::health::{
        JournalBootId, JournalSeverity, diagnostic_scratch,
        log_snapshot::{
            Header, KERNEL_JOURNAL_SOURCE, MAX_BYTES as MAX_JOURNAL_BYTES, Scope,
            file::{open_read_only, open_snapshot_file},
        },
        saved::HISTORY_BYTES,
    },
    transcript,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{self, BufRead, BufReader, BufWriter, Read, Seek, Write},
    path::{Path, PathBuf},
};

pub mod cgroup;
pub mod compare;
pub mod victims;

const MAGIC: &[u8] = b"w11term SSH OOM evidence\n";
const VERSION: u8 = 1;
const HEADER_LIMIT: u64 = 4096;
const HASH_BYTES: usize = 32;
const HISTORY_NAME: &str = "health.json";
const JOURNAL_NAME: &str = "kernel.txt";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema_version: u8,
    history_bytes: u64,
    journal_bytes: u64,
    seconds_before_latest_interval: u64,
}

#[derive(Serialize)]
pub struct Evidence {
    pub endpoint: String,
    pub boot_id: String,
    seconds_before_latest_interval: u64,
    pub oom_increase: SavedOomIncrease,
}

#[derive(Serialize)]
pub struct Unpacked {
    directory: PathBuf,
    history_file: PathBuf,
    journal_file: PathBuf,
    evidence: Evidence,
}

/// Keeps the verified journal in a private scratch directory while its viewer is open.
pub struct Journal {
    directory: tempfile::TempDir,
    pub seconds_before_latest_interval: u64,
}

impl Journal {
    pub fn path(&self) -> PathBuf {
        self.directory.path().join(JOURNAL_NAME)
    }
}

struct Contents {
    history: SavedHistory,
    history_bytes: Vec<u8>,
    evidence: Evidence,
}

pub fn inspect(bundle: &Path, cancel: &TransferCancel) -> Result<(SavedHistory, Journal)> {
    let (contents, journal) = open_private(bundle, cancel)?;
    Ok((contents.history, journal))
}

#[derive(Serialize)]
pub struct Summary {
    pub evidence: Evidence,
    pub journal: victims::Summary,
}

pub fn summarize(bundle: &Path, cancel: &TransferCancel) -> Result<Summary> {
    inspect_summary(bundle, cancel, None).map(|(summary, _)| summary)
}

fn inspect_summary(
    bundle: &Path,
    cancel: &TransferCancel,
    observe: Option<&mut dyn FnMut(&victims::Victim)>,
) -> Result<(Summary, Journal)> {
    let (contents, journal) = open_private(bundle, cancel)?;
    let summary = Summary {
        evidence: contents.evidence,
        journal: victims::scan_with(&journal, cancel, observe)?,
    };
    Ok((summary, journal))
}

fn open_private(bundle: &Path, cancel: &TransferCancel) -> Result<(Contents, Journal)> {
    let directory = diagnostic_scratch::tempdir()?;
    let contents = read_bundle(bundle, directory.path(), Some(cancel))?;
    let journal = Journal {
        directory,
        seconds_before_latest_interval: contents.evidence.seconds_before_latest_interval,
    };
    Ok((contents, journal))
}

fn validate_evidence(
    history: &SavedHistory,
    journal: &Header,
    interval_age: Option<u64>,
) -> Result<Evidence> {
    let (age, increase) = select_increase(history, interval_age)?;
    let boot = history
        .boot_id
        .as_deref()
        .and_then(JournalBootId::from_kernel_id)
        .context("The OOM evidence needs a Linux boot ID")?;
    let (host, user, port) = history.endpoint_parts();
    let endpoint = safe_text(&ssh_endpoint(user, host, port));
    let endpoint_matches = endpoint
        .rsplit_once('@')
        .zip(journal.endpoint.rsplit_once('@'))
        .is_some_and(|((expected_user, expected_host), (user, host))| {
            expected_user == user && expected_host.eq_ignore_ascii_case(host)
        });
    ensure!(
        endpoint_matches,
        "The SSH log endpoint does not match the Health history"
    );
    ensure!(
        journal.source == KERNEL_JOURNAL_SOURCE && journal.severity == JournalSeverity::All,
        "Choose a kernel journal snapshot captured with all severities"
    );
    ensure!(
        journal.boot.as_ref() == Some(&boot),
        "The kernel journal boot does not match the Health history"
    );
    let range = increase.range().context("Invalid saved OOM probe window")?;
    ensure!(
        journal.scope == Scope::Range(range),
        "The kernel journal range does not match the saved OOM probe window"
    );
    ensure!(
        journal.dropped == 0 && !journal.shortened,
        "The kernel journal snapshot has dropped or shortened lines"
    );
    Ok(Evidence {
        endpoint,
        boot_id: boot.as_str().into(),
        seconds_before_latest_interval: age,
        oom_increase: increase.into(),
    })
}

/// Packages both original files after matching the journal to the selected incident.
pub fn pack(
    history_path: &Path,
    journal_path: &Path,
    interval_age: Option<u64>,
    destination: &Path,
) -> Result<Evidence> {
    ensure!(
        !destination.try_exists()?,
        "The OOM evidence bundle destination already exists"
    );
    let history_bytes =
        read_history(history_path).context("Reading the original Health history")?;
    let mut journal = open_read_only(journal_path).context("Opening the SSH log snapshot")?;
    let (manifest, evidence) = prepare(&history_bytes, &mut journal, interval_age)?;
    transcript::save_with(destination, false, |file| {
        write_bundle(file, &history_bytes, &mut journal, &manifest)
    })?;
    Ok(evidence)
}

/// Writes an already captured journal and frozen history to a caller's staged export.
pub fn write(
    output: impl Write,
    history_bytes: &[u8],
    journal: &mut File,
    interval_age: u64,
) -> Result<()> {
    let (manifest, _) = prepare(history_bytes, journal, Some(interval_age))?;
    write_bundle(output, history_bytes, journal, &manifest)?;
    Ok(())
}

fn prepare(
    history_bytes: &[u8],
    journal: &mut File,
    interval_age: Option<u64>,
) -> Result<(Manifest, Evidence)> {
    ensure!(
        history_bytes.len() as u64 <= HISTORY_BYTES,
        "SSH Health history exceeds 17 MiB"
    );
    let history = SavedHistory::parse(history_bytes)?;
    let metadata = journal.metadata()?;
    ensure!(metadata.is_file(), "Choose a regular SSH log snapshot file");
    ensure!(
        metadata.len() <= MAX_JOURNAL_BYTES,
        "The SSH log snapshot exceeds its byte limit"
    );
    journal.rewind()?;
    let header = Header::read(&mut BufReader::new(&mut *journal))?;
    let evidence = validate_evidence(&history, &header, interval_age)?;
    journal.rewind()?;
    let manifest = Manifest {
        schema_version: VERSION,
        history_bytes: history_bytes.len() as u64,
        journal_bytes: metadata.len(),
        seconds_before_latest_interval: evidence.seconds_before_latest_interval,
    };
    Ok((manifest, evidence))
}

fn write_bundle(
    output: impl Write,
    history_bytes: &[u8],
    journal: &mut File,
    manifest: &Manifest,
) -> io::Result<()> {
    let mut output = BufWriter::new(output);
    output.write_all(MAGIC)?;
    serde_json::to_writer(&mut output, manifest).map_err(io::Error::other)?;
    output.write_all(b"\n")?;
    output.write_all(history_bytes)?;
    output.write_all(&Sha256::digest(history_bytes))?;
    let digest = copy_and_hash(journal, &mut output, manifest.journal_bytes, None)?;
    output.write_all(&digest)?;
    output.flush()
}

/// Restores verified copies in a new directory on the destination volume.
pub fn unpack(bundle: &Path, destination: &Path) -> Result<Unpacked> {
    ensure!(
        destination.is_absolute() && destination.file_name().is_some(),
        "Choose an absolute path for a new OOM evidence folder"
    );
    let parent = destination
        .parent()
        .context("The OOM evidence folder has no parent")?;
    ensure!(
        parent.is_dir(),
        "The OOM evidence parent directory does not exist"
    );
    ensure!(
        !destination.try_exists()?,
        "The OOM evidence destination already exists"
    );
    let stage = tempfile::Builder::new()
        .prefix(".w11term-oom-")
        .tempdir_in(parent)?;
    let Contents {
        history_bytes,
        evidence,
        ..
    } = read_bundle(bundle, stage.path(), None)?;
    let mut history_file = File::create_new(stage.path().join(HISTORY_NAME))?;
    history_file.write_all(&history_bytes)?;
    history_file.sync_all()?;
    drop(history_file);
    publish_new_directory(stage.path(), destination, || false)
        .context("Publishing the verified OOM evidence folder")?;
    let _ = stage.keep();
    Ok(Unpacked {
        directory: destination.to_owned(),
        history_file: destination.join(HISTORY_NAME),
        journal_file: destination.join(JOURNAL_NAME),
        evidence,
    })
}

fn read_bundle(
    bundle: &Path,
    directory: &Path,
    cancel: Option<&TransferCancel>,
) -> Result<Contents> {
    let archive = open_read_only(bundle).context("Opening the SSH OOM evidence bundle")?;
    let metadata = archive.metadata()?;
    ensure!(
        metadata.is_file(),
        "Choose a regular SSH OOM evidence bundle file"
    );
    let mut input = BufReader::new(archive);
    let manifest = read_manifest(&mut input, metadata.len())?;

    let mut history_bytes = vec![0; manifest.history_bytes as usize];
    input.read_exact(&mut history_bytes)?;
    verify_digest(
        &mut input,
        Sha256::digest(&history_bytes).into(),
        "Health history",
    )?;
    let history = SavedHistory::parse(&history_bytes)?;
    let journal_path = directory.join(JOURNAL_NAME);
    let mut journal = BufWriter::new(File::create_new(&journal_path)?);
    let digest = copy_and_hash(&mut input, &mut journal, manifest.journal_bytes, cancel)?;
    verify_digest(&mut input, digest, "kernel journal")?;
    journal.flush()?;
    journal.get_ref().sync_all()?;
    drop(journal);
    let (_, header) = open_snapshot_file(&journal_path)?;
    let evidence = validate_evidence(
        &history,
        &header,
        Some(manifest.seconds_before_latest_interval),
    )?;
    ensure!(
        !cancel.is_some_and(TransferCancel::is_cancelled),
        "Opening OOM evidence was canceled"
    );
    Ok(Contents {
        history,
        history_bytes,
        evidence,
    })
}

fn read_manifest(input: &mut impl BufRead, length: u64) -> Result<Manifest> {
    let mut prefix = [0; MAGIC.len()];
    input
        .read_exact(&mut prefix)
        .context("Reading the SSH OOM evidence header")?;
    ensure!(prefix == MAGIC, "Choose a saved SSH OOM evidence bundle");
    let mut line = Vec::new();
    input.take(HEADER_LIMIT).read_until(b'\n', &mut line)?;
    ensure!(
        line.last() == Some(&b'\n'),
        "Invalid SSH OOM evidence header"
    );
    let manifest: Manifest =
        serde_json::from_slice(&line).context("Reading the SSH OOM evidence manifest")?;
    ensure!(
        manifest.schema_version == VERSION,
        "Unsupported SSH OOM evidence version"
    );
    ensure!(
        (1..=HISTORY_BYTES).contains(&manifest.history_bytes)
            && (1..=MAX_JOURNAL_BYTES).contains(&manifest.journal_bytes),
        "Invalid SSH OOM evidence payload size"
    );
    ensure!(
        length
            == (MAGIC.len() + line.len() + 2 * HASH_BYTES) as u64
                + manifest.history_bytes
                + manifest.journal_bytes,
        "SSH OOM evidence length does not match its manifest"
    );
    Ok(manifest)
}

fn copy_and_hash(
    input: &mut impl Read,
    output: &mut impl Write,
    mut remaining: u64,
    cancel: Option<&TransferCancel>,
) -> io::Result<[u8; HASH_BYTES]> {
    let mut hash = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    while remaining > 0 {
        if cancel.is_some_and(TransferCancel::is_cancelled) {
            return Err(io::Error::other("Opening OOM evidence was canceled"));
        }
        let size = remaining.min(buffer.len() as u64) as usize;
        let chunk = &mut buffer[..size];
        input.read_exact(chunk)?;
        output.write_all(chunk)?;
        hash.update(chunk);
        remaining -= size as u64;
    }
    Ok(hash.finalize().into())
}

fn verify_digest(input: &mut impl Read, actual: [u8; HASH_BYTES], payload: &str) -> Result<()> {
    let mut expected = [0; HASH_BYTES];
    input.read_exact(&mut expected)?;
    ensure!(
        expected == actual,
        "The bundled {payload} checksum does not match"
    );
    Ok(())
}
