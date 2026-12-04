use super::{SnapshotScan, TimeWindow, local_time, timeline::read_snapshot_digest};
use crate::{
    sftp::TransferCancel,
    ssh::health::log_snapshot::{
        bookmarks::{Store, digest_hex},
        context::excerpt_text,
        file::open_snapshot_file,
        text::{leading_timestamp, log_line},
        timeline_report::{BOOKMARK_FORMAT, Hit, MAX_SOURCES, Report, Source},
    },
};
use anyhow::{Context, Result, ensure};
use std::{collections::HashSet, num::NonZeroUsize, path::PathBuf};

/// Builds a timeline from the bookmarks for the exact bytes of the chosen snapshots.
pub fn build(paths: &[PathBuf], store: &Store, cancel: &TransferCancel) -> Result<Report> {
    build_reporting(paths, store, cancel, |_, _| Ok(()))
}

pub fn build_reporting(
    paths: &[PathBuf],
    store: &Store,
    cancel: &TransferCancel,
    mut verify: impl FnMut(usize, usize) -> Result<()>,
) -> Result<Report> {
    ensure!(
        (1..=MAX_SOURCES).contains(&paths.len()) && paths.iter().all(|path| path.is_absolute()),
        "Choose up to {MAX_SOURCES} saved SSH log snapshots by absolute path"
    );
    let mut files = Vec::new();
    let mut hits = Vec::new();
    let mut seen = HashSet::new();
    for (index, path) in paths.iter().enumerate() {
        ensure!(
            !cancel.is_cancelled(),
            "Building the bookmark timeline was canceled"
        );
        verify(index + 1, paths.len())?;
        let (file, header) =
            open_snapshot_file(path).with_context(|| format!("Opening {}", path.display()))?;
        let digest = read_snapshot_digest(&file, cancel)?;
        if !seen.insert(digest) {
            continue;
        }
        let entries = store.open(&digest, None)?;
        if entries.is_empty() {
            continue;
        }
        let file_index = files.len();
        let mut scan =
            SnapshotScan::from_snapshot(file, header, TimeWindow::default(), false, cancel)?;
        let mut marks = entries.iter().peekable();
        while let Some(entry) = scan.next_record(true)? {
            let Some((&line, label)) = marks.peek().copied() else {
                continue;
            };
            ensure!(
                entry.line <= line,
                "Bookmarked line {line} is unavailable in {}",
                path.display()
            );
            if entry.line == line {
                let instant = leading_timestamp(entry.bytes).map(|stamp| stamp.to_utc());
                let (text, _) = excerpt_text(&log_line(entry.bytes), entry.shortened);
                hits.push((
                    (instant.is_none(), instant, file_index, line),
                    Hit {
                        timestamp: instant.map(local_time),
                        path: None,
                        file_index,
                        line: NonZeroUsize::new(line).context("The bookmark has no line number")?,
                        text,
                        bookmark_label: Some(label.clone()),
                    },
                ));
                marks.next();
            }
        }
        if let Some((line, _)) = marks.next() {
            anyhow::bail!(
                "Bookmarked line {line} is unavailable in {}",
                path.display()
            );
        }
        let coverage = scan.into_coverage();
        files.push(Source {
            path: path.clone(),
            endpoint: Some(coverage.endpoint),
            source: Some(coverage.source),
            error: None,
            snapshot_sha256: Some(digest_hex(&digest)),
            match_count: Some(entries.len()),
            dropped_lines: Some(coverage.dropped_lines),
            shortened: Some(coverage.shortened),
            retained_lines: Some(coverage.retained_lines),
            oversized_lines: Some(coverage.oversized_lines),
            time_window: None,
            context: None,
        });
    }
    ensure!(
        !hits.is_empty(),
        "The selected snapshots have no saved bookmarks"
    );
    ensure!(
        !cancel.is_cancelled(),
        "Building the bookmark timeline was canceled"
    );
    hits.sort_unstable_by_key(|(key, _)| *key);
    Ok(Report {
        format: BOOKMARK_FORMAT.into(),
        query: "Saved SSH log bookmarks".into(),
        match_count: hits.len() as u64,
        files,
        timeline: hits.into_iter().map(|(_, hit)| hit).collect(),
        failed_files: 0,
        next_after_entry: None,
        entry_offset: 0,
        search: None,
    })
}
