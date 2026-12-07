use super::{FileCoverage, SnapshotInput, SnapshotScan, TimeWindow, local_time, read_context};
use crate::{
    sftp::TransferCancel,
    ssh::health::log_snapshot::{
        Header, bookmarks,
        file::{open_linked_snapshot_file, open_snapshot_file, scan_snapshot},
        text::{Query, TimestampFormat, log_line, without_timestamp},
        timeline_report::{
            ContextBlock, FORMAT, Hit, MAX_CONTEXT_LINES, MAX_HITS, MAX_SOURCES, Report,
            SavedSearch, Source,
        },
    },
};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::{
    collections::BinaryHeap,
    fs::File,
    io::{Seek, SeekFrom},
    num::NonZeroUsize,
    ops::RangeInclusive,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
pub struct Key {
    instant: DateTime<Utc>,
    file: usize,
    line: usize,
}

impl Key {
    pub fn parse(token: &str) -> Result<Self> {
        let invalid = "Invalid --after-entry cursor";
        let (instant, location) = token.split_once('/').context(invalid)?;
        let (seconds, nanos) = instant.split_once('.').context(invalid)?;
        let (file, line) = location.split_once(':').context(invalid)?;
        let key = Self {
            instant: DateTime::from_timestamp(
                seconds.parse().context(invalid)?,
                nanos.parse().context(invalid)?,
            )
            .context(invalid)?,
            file: file.parse().context(invalid)?,
            line: line.parse().context(invalid)?,
        };
        ensure!(key.file > 0 && key.line > 0, "{invalid}");
        Ok(key)
    }

    pub(in crate::ssh::health::log_snapshot) fn identifies(self, hit: &Hit) -> bool {
        self.file == hit.file_index + 1
            && self.line == hit.line.get()
            && hit.timestamp.as_deref().is_some_and(|time| {
                DateTime::parse_from_rfc3339(time).is_ok_and(|timestamp| timestamp == self.instant)
            })
    }

    pub fn token(self) -> String {
        format!(
            "{}.{:09}/{}:{}",
            self.instant.timestamp(),
            self.instant.timestamp_subsec_nanos(),
            self.file,
            self.line
        )
    }
}

#[derive(Serialize)]
pub struct FileReport {
    #[serde(flatten)]
    coverage: FileCoverage,
    pub match_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    context: Option<Vec<ContextBlock>>,
}

struct ScannedFile {
    report: FileReport,
    input: Option<SnapshotInput>,
}

pub struct Request {
    pub timestamps: TimestampFormat,
    pub window: TimeWindow,
    pub limit: usize,
    pub context_lines: Option<usize>,
    pub after_entry: Option<Key>,
    pub verify_after_entry: bool,
}

pub struct Page {
    pub files: Vec<(PathBuf, Result<FileReport>)>,
    pub hits: Vec<Hit>,
    pub next: Option<Key>,
}

impl Page {
    pub fn into_report(self, query: &Query, request: &Request, entry_offset: usize) -> Report {
        let mut match_count = 0;
        let mut failed_files = 0;
        let files = self
            .files
            .into_iter()
            .map(|(path, result)| match result {
                Ok(file) => {
                    match_count += file.match_count as u64;
                    Source {
                        path,
                        endpoint: Some(file.coverage.endpoint),
                        source: Some(file.coverage.source),
                        error: None,
                        snapshot_sha256: None,
                        match_count: Some(file.match_count),
                        dropped_lines: Some(file.coverage.dropped_lines),
                        shortened: Some(file.coverage.shortened),
                        retained_lines: Some(file.coverage.retained_lines),
                        oversized_lines: Some(file.coverage.oversized_lines),
                        time_window: file.coverage.time_window,
                        context: file.context,
                    }
                }
                Err(error) => {
                    failed_files += 1;
                    Source {
                        path,
                        endpoint: None,
                        source: None,
                        error: Some(format!("{error:#}")),
                        snapshot_sha256: None,
                        match_count: None,
                        dropped_lines: None,
                        shortened: None,
                        retained_lines: None,
                        oversized_lines: None,
                        time_window: None,
                        context: None,
                    }
                }
            })
            .collect();
        Report {
            format: FORMAT.into(),
            query: query.text.clone(),
            files,
            match_count,
            failed_files,
            timeline: self.hits,
            next_after_entry: self.next.map(Key::token),
            entry_offset,
            search: Some(SavedSearch {
                regex: query.regex,
                match_case: query.match_case,
                timestamps: request.timestamps,
                from: request.window.from.map(local_time),
                before: request.window.before.map(local_time),
                context_lines: request.context_lines,
            }),
        }
    }
}

pub(in crate::ssh::health::log_snapshot) struct VerifiedSource {
    pub file: File,
    pub retained: RangeInclusive<usize>,
    pub source: bookmarks::Source,
    digest: Option<bookmarks::Digest>,
}

impl VerifiedSource {
    pub(in crate::ssh::health::log_snapshot) fn digest(
        &self,
        cancel: &TransferCancel,
    ) -> Result<bookmarks::Digest> {
        self.digest
            .map_or_else(|| read_snapshot_digest(&self.file, cancel), Ok)
    }
}

pub(super) fn read_snapshot_digest(
    file: &File,
    cancel: &TransferCancel,
) -> Result<bookmarks::Digest> {
    scan_snapshot(
        file,
        0,
        || {
            ensure!(
                !cancel.is_cancelled(),
                "Reading the SSH log snapshot was canceled"
            );
            Ok(())
        },
        |_| Ok(()),
    )
}

pub(in crate::ssh::health::log_snapshot) fn verify_source<'a>(
    path: &Path,
    (file, header): (File, Header),
    source: &Source,
    hits: impl Iterator<Item = &'a Hit>,
    cancel: &TransferCancel,
) -> Result<VerifiedSource> {
    let digest = source.snapshot_digest();
    ensure!(
        !cancel.is_cancelled(),
        "Relinking the SSH log snapshot was canceled"
    );
    let mut scan = SnapshotScan::from_snapshot(
        file,
        header,
        TimeWindow::default(),
        digest.is_none(),
        cancel,
    )?;
    let coverage = &scan.coverage;
    ensure!(
        source.endpoint.as_deref() == Some(coverage.endpoint.as_str())
            && source.source.as_deref() == Some(coverage.source.as_str()),
        "The chosen snapshot is from a different SSH source"
    );
    ensure!(
        source
            .dropped_lines
            .is_none_or(|count| count == coverage.dropped_lines)
            && source
                .shortened
                .is_none_or(|shortened| shortened == coverage.shortened),
        "The chosen snapshot has different retained coverage"
    );

    if let Some(expected) = digest {
        ensure!(
            read_snapshot_digest(scan.input.reader.get_ref(), cancel)? == expected,
            "The chosen snapshot does not match the bookmarked timeline fingerprint"
        );
        scan.input
            .reader
            .seek(SeekFrom::Start(scan.input.body_offset))?;
        while scan.next_entry()?.is_some() {}
    } else {
        verify_search_hits(&mut scan, hits)?;
    }
    ensure!(
        !cancel.is_cancelled(),
        "Relinking the SSH log snapshot was canceled"
    );
    ensure!(
        source
            .retained_lines
            .is_none_or(|count| count == scan.coverage.retained_lines),
        "The chosen snapshot has different retained coverage"
    );
    let dropped = scan.coverage.dropped_lines;
    let count = scan.coverage.retained_lines;
    let last = if count == 0 { 0 } else { dropped + count };
    Ok(VerifiedSource {
        source: bookmarks::Source::new(
            path.to_owned(),
            &scan.coverage.endpoint,
            &scan.coverage.source,
        ),
        file: scan.input.reader.into_inner(),
        retained: dropped.saturating_add(1)..=last,
        digest,
    })
}

fn verify_search_hits<'a>(
    scan: &mut SnapshotScan,
    hits: impl Iterator<Item = &'a Hit>,
) -> Result<()> {
    let mut hits: Vec<_> = hits.collect();
    hits.sort_unstable_by_key(|hit| hit.line);
    let mut hits = hits.into_iter().peekable();
    while let Some(entry) = scan.next_entry()? {
        let Some(hit) = hits.peek().filter(|hit| hit.line.get() <= entry.line) else {
            continue;
        };
        let expected = DateTime::parse_from_rfc3339(
            hit.timestamp
                .as_deref()
                .context("The saved timeline entry has no timestamp")?,
        )
        .context("The saved timeline entry has an invalid timestamp")?;
        ensure!(
            hit.line.get() == entry.line
                && entry.instant.is_some_and(|stamp| stamp == expected)
                && without_timestamp(&log_line(entry.bytes)) == without_timestamp(&hit.text),
            "The chosen snapshot does not match the saved entry at line {}",
            hit.line
        );
        hits.next();
    }
    if let Some(hit) = hits.next() {
        anyhow::bail!(
            "The chosen snapshot does not contain the saved entry at line {}",
            hit.line
        );
    }
    Ok(())
}

type Matches = BinaryHeap<(Key, String)>;

pub fn search(
    paths: &[PathBuf],
    request: &Request,
    pattern: &regex::Regex,
    cancel: &TransferCancel,
) -> Result<Page> {
    search_sources(paths, request, pattern, cancel, open_snapshot_file)
}

/// Search the sources named by a saved timeline using only pinned local file handles.
pub fn search_linked(
    report: &Report,
    request: &Request,
    pattern: &regex::Regex,
    cancel: &TransferCancel,
) -> Result<Page> {
    let paths: Vec<_> = report.files.iter().map(|file| file.path.clone()).collect();
    search_sources(&paths, request, pattern, cancel, open_linked_snapshot_file)
}

fn search_sources(
    paths: &[PathBuf],
    request: &Request,
    pattern: &regex::Regex,
    cancel: &TransferCancel,
    open: fn(&Path) -> Result<(File, Header)>,
) -> Result<Page> {
    ensure!(
        (1..=MAX_SOURCES).contains(&paths.len()),
        "Choose 1 through {MAX_SOURCES} SSH log snapshots"
    );
    ensure!(
        (1..=MAX_HITS).contains(&request.limit),
        "Invalid timeline page size"
    );
    ensure!(
        request
            .context_lines
            .is_none_or(|radius| (1..=MAX_CONTEXT_LINES).contains(&radius)),
        "Invalid timeline context size"
    );
    ensure!(
        request
            .after_entry
            .is_none_or(|key| key.file <= paths.len()),
        "The --after-entry cursor references a file outside the input list"
    );
    request.window.validate()?;
    let mut matches = Matches::new();
    let mut files = Vec::with_capacity(paths.len());
    for (index, path) in paths.iter().enumerate() {
        let file_number = index + 1;
        ensure!(!cancel.is_cancelled(), "SSH log search canceled");
        let result = open(path)
            .and_then(|snapshot| search_file(snapshot, file_number, request, pattern, cancel));
        ensure!(!cancel.is_cancelled(), "SSH log search canceled");
        let anchor_source = request.verify_after_entry
            && request
                .after_entry
                .is_some_and(|key| key.file == file_number);
        let result = if anchor_source {
            Ok(result.with_context(|| {
                format!(
                    "Verifying the saved timeline position in {}",
                    path.display()
                )
            })?)
        } else {
            result
        };
        files.push(result.map(|(file, local)| {
            // Commit the candidates only after the entire file was read.
            for (key, text) in local {
                retain(&mut matches, request.limit, key, || text);
            }
            file
        }));
    }

    let matches = matches.into_sorted_vec();
    if let Some(radius) = request.context_lines {
        let mut anchors = vec![Vec::new(); paths.len()];
        for (key, _) in &matches {
            anchors[key.file - 1].push(key.line);
        }
        for ((file, path), mut anchors) in files.iter_mut().zip(paths).zip(anchors) {
            if let Ok(file) = file {
                anchors.sort_unstable();
                let mut input = file
                    .input
                    .take()
                    .context("The scanned snapshot is unavailable")?;
                file.report.context = Some(
                    read_context(
                        &mut input,
                        &file.report.coverage,
                        &anchors,
                        radius,
                        request.timestamps,
                    )
                    .with_context(|| format!("Reading context in {}", path.display()))?,
                );
            }
        }
    }

    ensure!(!cancel.is_cancelled(), "SSH log search canceled");
    let files: Vec<_> = files
        .into_iter()
        .map(|result| result.map(|file| file.report))
        .collect();
    let total = files
        .iter()
        .filter_map(|file| file.as_ref().ok())
        .map(|file| file.match_count as u64)
        .sum::<u64>();
    let next = matches
        .last()
        .filter(|_| total > matches.len() as u64)
        .map(|(key, _)| *key);
    let hits = matches
        .into_iter()
        .map(|(key, text)| {
            let file_index = key.file - 1;
            Hit {
                timestamp: Some(local_time(key.instant)),
                path: Some(paths[file_index].clone()),
                file_index,
                line: NonZeroUsize::new(key.line).expect("snapshot line numbers start at one"),
                text,
                bookmark_label: None,
            }
        })
        .collect();
    Ok(Page {
        files: paths.iter().cloned().zip(files).collect(),
        hits,
        next,
    })
}

fn search_file(
    (snapshot, header): (File, Header),
    file: usize,
    request: &Request,
    pattern: &regex::Regex,
    cancel: &TransferCancel,
) -> Result<(ScannedFile, Matches)> {
    let mut scan = SnapshotScan::from_snapshot(snapshot, header, request.window, true, cancel)?;
    let mut matches = Matches::new();
    let mut match_count = 0;
    let expected_anchor = request
        .after_entry
        .filter(|key| request.verify_after_entry && key.file == file);
    let mut missing_anchor = expected_anchor.is_some();
    while let Some(entry) = scan.next_entry()? {
        let key = Key {
            instant: entry
                .instant
                .context("Timeline entry is missing its timestamp")?,
            file,
            line: entry.line,
        };
        if expected_anchor == Some(key) {
            missing_anchor = false;
        }
        if request.after_entry.is_some_and(|after| key <= after) {
            continue;
        }
        let text = log_line(entry.bytes);
        let text = request.timestamps.for_line(&text);
        if pattern.is_match(&text) {
            match_count += 1;
            retain(&mut matches, request.limit, key, || text.into_owned());
        }
    }
    ensure!(
        !missing_anchor,
        "The original snapshot no longer contains the timeline entry at this position"
    );
    Ok((
        ScannedFile {
            report: FileReport {
                coverage: scan.coverage,
                match_count,
                context: None,
            },
            // Keep the opened file through context collection, even if its path is replaced.
            input: request.context_lines.is_some().then_some(scan.input),
        },
        matches,
    ))
}

// Keep the earliest page while scanning files that may be out of order.
fn retain(matches: &mut Matches, limit: usize, key: Key, text: impl FnOnce() -> String) {
    if matches.len() < limit {
        matches.push((key, text()));
    } else if let Some(mut latest) = matches.peek_mut()
        && key < latest.0
    {
        *latest = (key, text());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::health::log_snapshot::Header;
    use std::fs;

    #[test]
    fn relinking_a_source_without_hits_checks_retained_coverage() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let original = folder.path().join("original");
        let moved = folder.path().join("moved");
        let incomplete = folder.path().join("incomplete");
        let mut snapshot = Vec::new();
        Header::write_sftp_preamble(&mut snapshot, "user@server:22", "/var/log/app.log")?;
        snapshot.extend_from_slice(b"2026-11-01T10:30:00Z INFO background activity\n");
        fs::write(&incomplete, &snapshot)?;
        snapshot.extend_from_slice(b"2026-11-01T10:30:01Z INFO still running\n");
        fs::write(&original, snapshot)?;
        let query = Query {
            text: "ERROR".into(),
            ..Query::default()
        };
        let request = Request {
            timestamps: TimestampFormat::Windows,
            window: TimeWindow::default(),
            limit: 10,
            context_lines: None,
            after_entry: None,
            verify_after_entry: false,
        };
        let cancel = TransferCancel::default();
        let page = search(
            std::slice::from_ref(&original),
            &request,
            &query.compile()?,
            &cancel,
        )?;
        let report = page.into_report(&query, &request, 0);
        assert!(report.timeline.is_empty());
        assert_eq!(
            report.open_verified_source(0, &cancel)?.1.endpoint,
            "user@server:22"
        );

        fs::rename(&original, &moved)?;
        assert!(matches!(
            report.open_verified_source(0, &cancel),
            Err(error) if format!("{error:#}").contains("unavailable as a local file")
        ));
        let relocated = report.relinked(0, moved.clone(), &cancel)?;
        assert_eq!(relocated.files[0].path, moved);
        assert_eq!(
            relocated.open_verified_source(0, &cancel)?.1.endpoint,
            "user@server:22"
        );
        assert!(!relocated.has_local_source_bookmarks(0));
        fs::write(moved.with_extension("w11bookmarks"), b"bookmarks")?;
        assert!(relocated.has_local_source_bookmarks(0));
        assert_eq!(report.files[0].path, original);
        assert!(matches!(
            report.relinked(0, incomplete, &cancel),
            Err(error) if format!("{error:#}").contains("different retained coverage")
        ));
        Ok(())
    }

    #[test]
    fn canceled_search_is_not_a_partial_timeline() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let paths = [directory.path().join("missing.txt")];
        let request = Request {
            timestamps: TimestampFormat::Windows,
            window: TimeWindow::default(),
            limit: 10,
            context_lines: None,
            after_entry: None,
            verify_after_entry: false,
        };
        let cancel = TransferCancel::default();
        cancel.cancel();
        let result = search(&paths, &request, &regex::Regex::new("ERROR")?, &cancel);
        assert!(matches!(result, Err(error) if error.to_string() == "SSH log search canceled"));
        Ok(())
    }

    #[test]
    fn context_uses_the_scanned_file_even_if_the_path_is_replaced() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("log.txt");
        let mut snapshot = Vec::new();
        Header::write_sftp_preamble(&mut snapshot, "user@server:22", "/var/log/app.log")?;
        snapshot.extend_from_slice(b"2026-11-01T10:30:00Z ERROR\noriginal detail\n");
        fs::write(&path, snapshot)?;
        let request = Request {
            timestamps: TimestampFormat::Windows,
            window: TimeWindow::default(),
            limit: 50,
            context_lines: Some(1),
            after_entry: None,
            verify_after_entry: false,
        };
        let pattern = regex::Regex::new("ERROR")?;
        let (file, matches) = search_file(
            open_linked_snapshot_file(&path)?,
            1,
            &request,
            &pattern,
            &TransferCancel::default(),
        )?;
        fs::rename(&path, directory.path().join("moved.txt"))?;
        fs::write(&path, b"replacement log")?;

        let mut input = file.input.context("Missing context input")?;
        let line = matches.peek().context("Missing match")?.0.line;
        let blocks = read_context(
            &mut input,
            &file.report.coverage,
            &[line],
            1,
            request.timestamps,
        )?;
        assert_eq!(blocks[0].lines[1].line, 2);
        assert_eq!(blocks[0].lines[1].text, "original detail");
        assert!(!blocks[0].lines[1].matched);
        Ok(())
    }
}
