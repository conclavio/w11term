use super::{BatchOutput, FileCoverage, Options, SnapshotScan, local_time};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::{collections::BinaryHeap, io::Write, path::Path, process::ExitCode};
use w11term::ssh::health::log_snapshot::text::log_line;

#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
pub(super) struct Key {
    instant: DateTime<Utc>,
    file: usize,
    line: usize,
}

impl Key {
    pub(super) fn parse(token: &str) -> Result<Self> {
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

    fn token(self) -> String {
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
struct FileReport {
    #[serde(flatten)]
    coverage: FileCoverage,
    match_count: usize,
}

#[derive(Serialize)]
struct TimelineEntry<'a> {
    timestamp: String,
    path: &'a str,
    line: usize,
    text: String,
}

type Matches = BinaryHeap<(Key, String)>;

pub(super) fn run(
    paths: &[String],
    options: &Options,
    pattern: &regex::Regex,
    stdout: &mut dyn Write,
) -> Result<ExitCode> {
    ensure!(
        options
            .after_entry
            .is_none_or(|key| key.file <= paths.len()),
        "The --after-entry cursor references a file outside the input list"
    );
    let mut output = BatchOutput::new(stdout)?;
    let mut matches = Matches::new();
    for (index, path) in paths.iter().enumerate() {
        let result =
            search_file(Path::new(path), index + 1, options, pattern).map(|(report, local)| {
                // Commit the candidates only after the entire file was read.
                for (key, text) in local {
                    retain(&mut matches, options.limit, key, || text);
                }
                (report.match_count, report)
            });
        output.file(path, result)?;
    }

    let matches = matches.into_sorted_vec();
    output.finish(|output, total| {
        let cursor = matches
            .last()
            .filter(|_| total > matches.len() as u64)
            .map(|(key, _)| key.token());
        let entries: Vec<_> = matches
            .into_iter()
            .map(|(key, text)| TimelineEntry {
                timestamp: local_time(key.instant),
                path: &paths[key.file - 1],
                line: key.line,
                text,
            })
            .collect();
        output.write_all(br#","timeline":"#)?;
        serde_json::to_writer(&mut *output, &entries)?;
        output.write_all(br#","next_after_entry":"#)?;
        serde_json::to_writer(&mut *output, &cursor)?;
        Ok(())
    })
}

fn search_file(
    path: &Path,
    file: usize,
    options: &Options,
    pattern: &regex::Regex,
) -> Result<(FileReport, Matches)> {
    let mut scan = SnapshotScan::open(path, options.window, true)?;
    let mut matches = Matches::new();
    let mut match_count = 0;
    while let Some(entry) = scan.next()? {
        let key = Key {
            instant: entry
                .instant
                .context("Timeline entry is missing its timestamp")?,
            file,
            line: entry.line,
        };
        if options.after_entry.is_some_and(|after| key <= after) {
            continue;
        }
        let text = log_line(entry.bytes);
        let text = options.timestamps.for_line(&text);
        if pattern.is_match(&text) {
            match_count += 1;
            retain(&mut matches, options.limit, key, || text.into_owned());
        }
    }
    Ok((
        FileReport {
            coverage: scan.coverage,
            match_count,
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
