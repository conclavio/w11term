use super::offline;
use anyhow::{Context, Result, bail, ensure};
use serde_json::json;
use std::{
    fs::File,
    io::{BufWriter, Write},
    ops::RangeInclusive,
    path,
};
use w11term::{
    sftp::TransferCancel,
    ssh::health::log_snapshot::{
        bookmarks::{Digest, Entries, Source, Store, digest_hex, portable},
        file::{open_snapshot_file, scan_snapshot},
        search::bookmarked,
    },
    transcript,
};

pub(crate) const LIST_VERB: &str = "list-ssh-log-bookmarks";
pub(crate) const LIST_HELP: &str = concat!(
    "w11term-cli list-ssh-log-bookmarks SNAPSHOT\n",
    "Lists local bookmarks for the exact saved SSH log snapshot."
);
pub(crate) const EXPORT_VERB: &str = "export-ssh-log-bookmarks";
pub(crate) const EXPORT_HELP: &str = concat!(
    "w11term-cli export-ssh-log-bookmarks SNAPSHOT --output-file BOOKMARKS\n",
    "Writes a new portable .w11bookmarks file and prints a JSON receipt."
);
pub(crate) const IMPORT_VERB: &str = "import-ssh-log-bookmarks";
pub(crate) const IMPORT_HELP: &str = concat!(
    "w11term-cli import-ssh-log-bookmarks SNAPSHOT BOOKMARKS\n",
    "Imports bookmarks for the matching snapshot and preserves conflicting local labels."
);
pub(crate) const TIMELINE_VERB: &str = "build-ssh-log-bookmark-timeline";
pub(crate) const TIMELINE_HELP: &str = concat!(
    "w11term-cli build-ssh-log-bookmark-timeline SNAPSHOT... --output-file TIMELINE\n",
    "Saves a timeline of the local bookmarks for the chosen SSH log snapshots."
);

struct Snapshot {
    source: Source,
    digest: Digest,
    retained: RangeInclusive<usize>,
    // Keep the snapshot protected against writes while using its identity.
    _file: File,
}

impl Snapshot {
    fn open(path: &str) -> Result<Self> {
        let path = path::absolute(path)?;
        let (file, header) = open_snapshot_file(&path)?;
        let mut newlines = 0;
        let mut unterminated = false;
        let digest = scan_snapshot(
            &file,
            header.body_offset,
            || Ok(()),
            |bytes| {
                newlines += bytes.iter().filter(|&&byte| byte == b'\n').count();
                unterminated = bytes.last() != Some(&b'\n');
                Ok(())
            },
        )?;
        let lines = newlines + usize::from(unterminated);
        let last = if lines == 0 {
            0
        } else {
            header
                .dropped
                .checked_add(lines)
                .context("The SSH log snapshot line count is out of range")?
        };
        Ok(Self {
            source: Source::snapshot(path, &header),
            digest,
            retained: header.dropped.saturating_add(1)..=last,
            _file: file,
        })
    }

    fn local_entries(&self) -> Result<Entries> {
        let entries = Store::user()?.open(&self.digest, None)?;
        ensure!(
            entries.keys().all(|line| self.retained.contains(line)),
            "A local bookmark refers to an unavailable line"
        );
        Ok(entries)
    }
}

pub(crate) fn list(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let [path] = args else { bail!("{LIST_HELP}") };
    let snapshot = Snapshot::open(path)?;
    let bookmarks: Vec<_> = snapshot
        .local_entries()?
        .into_iter()
        .map(|(line, label)| json!({"line": line, "label": label}))
        .collect();
    offline::write_reply(
        stdout,
        json!({
            "snapshot": snapshot.source.path,
            "snapshot_sha256": digest_hex(&snapshot.digest),
            "bookmarks": bookmarks,
        }),
    )
}

pub(crate) fn export(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let [path, flag, output] = args else {
        bail!("{EXPORT_HELP}")
    };
    ensure!(flag == "--output-file", "{EXPORT_HELP}");
    let output = path::absolute(output)?;
    let snapshot = Snapshot::open(path)?;
    let entries = snapshot.local_entries()?;
    ensure!(
        !entries.is_empty(),
        "There are no bookmarks for this snapshot"
    );
    transcript::save_with(&output, false, |file| {
        portable::write(file, &snapshot.digest, &entries)
    })?;
    offline::write_reply(
        stdout,
        json!({
            "path": output,
            "bookmark_count": entries.len(),
            "snapshot_sha256": digest_hex(&snapshot.digest),
        }),
    )
}

pub(crate) fn import(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let [path, input] = args else {
        bail!("{IMPORT_HELP}")
    };
    let snapshot = Snapshot::open(path)?;
    let file = File::open(input).context("Opening the portable SSH log bookmark file")?;
    ensure!(file.metadata()?.is_file(), "Choose a regular bookmark file");
    let imported = Store::user()?.import(
        file,
        &snapshot.digest,
        snapshot.retained,
        Some(&snapshot.source),
    )?;
    offline::write_reply(
        stdout,
        json!({
            "snapshot": snapshot.source.path,
            "snapshot_sha256": digest_hex(&snapshot.digest),
            "bookmark_count": imported.entries.len(),
            "added": imported.added,
            "unchanged": imported.unchanged,
            "conflicts": imported.conflicts,
        }),
    )
}

pub(crate) fn build_timeline(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let [snapshots @ .., flag, output] = args else {
        bail!("{TIMELINE_HELP}")
    };
    ensure!(
        flag == "--output-file"
            && !snapshots.is_empty()
            && snapshots.iter().all(|path| !path.starts_with("--")),
        "{TIMELINE_HELP}"
    );
    let snapshots = snapshots
        .iter()
        .map(path::absolute)
        .collect::<std::io::Result<Vec<_>>>()?;
    let output = path::absolute(output)?;
    let report = bookmarked::build(&snapshots, &Store::user()?, &TransferCancel::default())?;
    transcript::save_with(&output, false, |file| report.write(BufWriter::new(file)))?;
    offline::write_reply(
        stdout,
        json!({
            "path": output,
            "bookmark_count": report.timeline.len(),
            "source_count": report.files.len(),
            "untimestamped": report.timeline.iter().filter(|hit| hit.timestamp.is_none()).count(),
        }),
    )
}
