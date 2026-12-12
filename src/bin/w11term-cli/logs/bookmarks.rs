use super::offline;
use anyhow::{Context, Result, bail, ensure};
use serde_json::json;
use std::{
    fs::File,
    io::{BufWriter, Write},
    path,
};
use w11term::{
    sftp::TransferCancel,
    ssh::health::log_snapshot::{
        archive::{Member, Side},
        bookmarks::{Store, VerifiedSnapshot, digest_hex, portable},
        search::bookmarked,
    },
    transcript,
};

pub(crate) const LIST_VERB: &str = "list-ssh-log-bookmarks";
pub(crate) const LIST_HELP: &str = concat!(
    "w11term-cli list-ssh-log-bookmarks FILE [--side before|after]\n",
    "Lists local bookmarks for the exact saved SSH log snapshot."
);
pub(crate) const EXPORT_VERB: &str = "export-ssh-log-bookmarks";
pub(crate) const EXPORT_HELP: &str = concat!(
    "w11term-cli export-ssh-log-bookmarks FILE [--side before|after] --output-file BOOKMARKS\n",
    "Writes a new portable .w11bookmarks file and prints a JSON receipt."
);
pub(crate) const IMPORT_VERB: &str = "import-ssh-log-bookmarks";
pub(crate) const IMPORT_HELP: &str = concat!(
    "w11term-cli import-ssh-log-bookmarks FILE [--side before|after] BOOKMARKS\n",
    "Imports bookmarks for the matching snapshot and preserves conflicting local labels."
);
pub(crate) const TIMELINE_VERB: &str = "build-ssh-log-bookmark-timeline";
pub(crate) const TIMELINE_HELP: &str = concat!(
    "w11term-cli build-ssh-log-bookmark-timeline SNAPSHOT... --output-file TIMELINE\n",
    "Saves a timeline of the local bookmarks for the chosen SSH log snapshots."
);

fn target<'a>(
    args: &'a [String],
    help: &str,
) -> Result<(&'a path::Path, Option<Side>, &'a [String])> {
    let Some((file, rest)) = args.split_first() else {
        bail!("{help}")
    };
    let (side, rest) = match rest {
        [flag, value, rest @ ..] | [rest @ .., flag, value] if flag == "--side" => {
            (Some(value.parse()?), rest)
        }
        _ => (None, rest),
    };
    ensure!(!rest.iter().any(|arg| arg == "--side"), "{help}");
    Ok((path::Path::new(file), side, rest))
}

fn reply(
    stdout: &mut dyn Write,
    member: Option<Member>,
    mut result: serde_json::Value,
) -> Result<()> {
    if let Some(member) = member {
        result["archive"] = serde_json::to_value(member)?;
    }
    offline::write_reply(stdout, result)
}

pub(crate) fn list(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let (path, side, rest) = target(args, LIST_HELP)?;
    ensure!(rest.is_empty(), "{LIST_HELP}");
    let snapshot = VerifiedSnapshot::open(path, side)?;
    let bookmarks: Vec<_> = snapshot
        .local_entries(&Store::user()?)?
        .into_iter()
        .map(|(line, label)| json!({"line": line, "label": label}))
        .collect();
    reply(
        stdout,
        snapshot.member,
        json!({
            "snapshot": snapshot.source.path,
            "snapshot_sha256": digest_hex(&snapshot.digest),
            "bookmarks": bookmarks,
        }),
    )
}

pub(crate) fn export(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let (path, side, rest) = target(args, EXPORT_HELP)?;
    let [flag, output] = rest else {
        bail!("{EXPORT_HELP}")
    };
    ensure!(flag == "--output-file", "{EXPORT_HELP}");
    let output = path::absolute(output)?;
    let snapshot = VerifiedSnapshot::open(path, side)?;
    let entries = snapshot.local_entries(&Store::user()?)?;
    ensure!(
        !entries.is_empty(),
        "There are no bookmarks for this snapshot"
    );
    transcript::save_with(&output, false, |file| {
        portable::write(file, &snapshot.digest, &entries)
    })?;
    reply(
        stdout,
        snapshot.member,
        json!({
            "path": output,
            "bookmark_count": entries.len(),
            "snapshot_sha256": digest_hex(&snapshot.digest),
        }),
    )
}

pub(crate) fn import(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let (path, side, rest) = target(args, IMPORT_HELP)?;
    let [input] = rest else {
        bail!("{IMPORT_HELP}")
    };
    let snapshot = VerifiedSnapshot::open(path, side)?;
    let file = File::open(input).context("Opening the portable SSH log bookmark file")?;
    ensure!(file.metadata()?.is_file(), "Choose a regular bookmark file");
    let imported = Store::user()?.import(
        file,
        &snapshot.digest,
        snapshot.retained,
        Some(&snapshot.source),
    )?;
    reply(
        stdout,
        snapshot.member,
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
