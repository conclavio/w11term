use super::{Header, extract_member, open_read_only, open_snapshot_file};
use crate::{
    sftp::TransferCancel,
    ssh::health::group::watch::evidence::{JournalSourceEvidence, comparison::ARCHIVE_MAX_BYTES},
};
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs::File,
    io::{self, Read, Seek, Write},
    path::{Path, PathBuf},
};

const FILE_NAMES: [&str; 2] = ["before-watch.json", "after-watch.json"];

// A zero After length means both journal snapshots use the same evidence file.
pub(super) fn validate_lengths([before, after]: [u64; 2]) -> Result<()> {
    ensure!(
        (1..=ARCHIVE_MAX_BYTES).contains(&before) && after <= ARCHIVE_MAX_BYTES,
        "Attached watch evidence exceeds its size limit or is empty"
    );
    Ok(())
}

pub(super) struct Inputs {
    before: File,
    after: Option<File>,
    lengths: [u64; 2],
}

impl Inputs {
    pub(super) fn open([before_path, after_path]: [&Path; 2]) -> Result<Self> {
        let (before, first) = open_input(before_path).context("Opening Before watch evidence")?;
        let (after, second) = if before_path == after_path {
            (None, 0)
        } else {
            let (file, size) = open_input(after_path).context("Opening After watch evidence")?;
            (Some(file), size)
        };
        let lengths = [first, second];
        validate_lengths(lengths)?;
        Ok(Self {
            before,
            after,
            lengths,
        })
    }

    pub(super) fn lengths(&self) -> [u64; 2] {
        self.lengths
    }

    pub(super) fn validate(&mut self, [before, after]: [&Header; 2]) -> Result<()> {
        let evidence = read_evidence(&mut self.before, self.lengths[0]);
        check(before, &evidence).context("Verifying Before watch source")?;
        let result = match &mut self.after {
            Some(file) => {
                drop(evidence);
                check(after, &read_evidence(file, self.lengths[1]))
            }
            None => check(after, &evidence),
        };
        result.context("Verifying After watch source")
    }

    pub(super) fn write(&mut self, output: &mut impl Write) -> Result<()> {
        for (file, bytes) in std::iter::once(&mut self.before)
            .chain(self.after.as_mut())
            .zip(self.lengths)
        {
            file.rewind()?;
            ensure!(
                io::copy(&mut file.take(bytes), output)? == bytes,
                "Watch evidence ended while writing the SSH log comparison"
            );
        }
        Ok(())
    }
}

fn open_input(path: &Path) -> Result<(File, u64)> {
    let file = open_read_only(path).with_context(|| format!("Opening {}", path.display()))?;
    let metadata = file.metadata()?;
    ensure!(metadata.is_file(), "Choose a regular watch evidence file");
    ensure!(
        (1..=ARCHIVE_MAX_BYTES).contains(&metadata.len()),
        "Watch evidence exceeds its size limit or is empty"
    );
    Ok((file, metadata.len()))
}

fn read_evidence(input: &mut impl Read, length: u64) -> Result<JournalSourceEvidence> {
    let mut data = vec![0; length as usize];
    input
        .read_exact(&mut data)
        .context("Reading attached watch evidence")?;
    JournalSourceEvidence::parse(&data)
}

fn check(header: &Header, source: &Result<JournalSourceEvidence>) -> Result<()> {
    let provenance = header
        .watch_round
        .as_ref()
        .context("The snapshot has no source watch provenance")?;
    match source {
        Ok(evidence) => evidence.verify(provenance, &header.endpoint),
        Err(error) => bail!("{error:#}"),
    }
}

pub(super) fn check_archive(
    input: &mut impl Read,
    [first, second]: [u64; 2],
    [before, after]: [&Header; 2],
) -> [Result<()>; 2] {
    let evidence = read_evidence(input, first);
    let before_result = check(before, &evidence);
    let after_result = if second == 0 {
        check(after, &evidence)
    } else {
        drop(evidence);
        check(after, &read_evidence(input, second))
    };
    [before_result, after_result]
}

pub(super) fn extract(
    input: &mut impl Read,
    directory: &Path,
    [first, second]: [u64; 2],
    [before_log, after_log]: [&Path; 2],
    cancel: &TransferCancel,
) -> Result<[PathBuf; 2]> {
    let [before, after] = FILE_NAMES.map(|name| directory.join(name));
    extract_member(input, &before, first, cancel)?;
    let after = if second == 0 {
        before.clone()
    } else {
        extract_member(input, &after, second, cancel)?;
        after
    };
    ensure!(
        !cancel.is_cancelled(),
        "Opening the SSH log comparison was canceled"
    );
    let (_, before_header) =
        open_snapshot_file(before_log).context("Reading the Before log header")?;
    let (_, after_header) =
        open_snapshot_file(after_log).context("Reading the After log header")?;
    Inputs::open([&before, &after])?.validate([&before_header, &after_header])?;
    Ok([before, after])
}
