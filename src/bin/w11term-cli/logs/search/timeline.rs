use super::{
    BatchOutput, ContextBlock, FileCoverage, Options, SnapshotInput, SnapshotScan, local_time,
    read_context,
};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::{
    collections::BinaryHeap,
    io::{self, Write},
    path::{self, Path},
    process::ExitCode,
};
use w11term::{
    control::{Reply, VERSION},
    ssh::health::log_snapshot::{text::log_line, timeline_report::FORMAT},
    transcript,
};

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
    #[serde(skip_serializing_if = "Option::is_none")]
    context: Option<Vec<ContextBlock>>,
}

struct ScannedFile {
    report: FileReport,
    input: Option<SnapshotInput>,
}

#[derive(Serialize)]
struct TimelineEntry<'a> {
    timestamp: String,
    path: &'a str,
    file_index: usize,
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
    if let Some(destination) = &options.output_file {
        let resolved = paths
            .iter()
            .map(|source| {
                path::absolute(source).map(|source| source.to_string_lossy().into_owned())
            })
            .collect::<io::Result<Vec<_>>>()?;
        let mut status = ExitCode::SUCCESS;
        transcript::save_with(destination, false, |file| {
            status = write_timeline(&resolved, options, pattern, file).map_err(io::Error::other)?;
            Ok(())
        })?;
        let ok = status == ExitCode::SUCCESS;
        serde_json::to_writer(
            &mut *stdout,
            &Reply {
                version: VERSION,
                ok,
                result: Some(serde_json::json!({ "path": destination })),
                error: (!ok)
                    .then(|| "Saved a partial timeline report. See its file errors.".into()),
            },
        )?;
        writeln!(stdout)?;
        stdout.flush()?;
        return Ok(status);
    }
    write_timeline(paths, options, pattern, stdout)
}

fn write_timeline(
    paths: &[String],
    options: &Options,
    pattern: &regex::Regex,
    stdout: &mut dyn Write,
) -> Result<ExitCode> {
    let mut matches = Matches::new();
    let mut files = Vec::with_capacity(paths.len());
    for (index, path) in paths.iter().enumerate() {
        let result =
            search_file(Path::new(path), index + 1, options, pattern).map(|(file, local)| {
                // Commit the candidates only after the entire file was read.
                for (key, text) in local {
                    retain(&mut matches, options.limit, key, || text);
                }
                file
            });
        files.push(result);
    }

    let matches = matches.into_sorted_vec();
    if let Some(radius) = options.context_lines {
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
                        options.timestamps,
                    )
                    .with_context(|| format!("Reading context in {path}"))?,
                );
            }
        }
    }

    let mut output = BatchOutput::new(stdout)?;
    for (path, file) in paths.iter().zip(files) {
        output.file(
            path,
            file.map(|file| (file.report.match_count, file.report)),
        )?;
    }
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
                file_index: key.file - 1,
                line: key.line,
                text,
            })
            .collect();
        if options.output_file.is_some() {
            output.write_all(br#","format":"#)?;
            serde_json::to_writer(&mut *output, FORMAT)?;
            output.write_all(br#","query":"#)?;
            serde_json::to_writer(&mut *output, &options.query.text)?;
        }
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
) -> Result<(ScannedFile, Matches)> {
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
        ScannedFile {
            report: FileReport {
                coverage: scan.coverage,
                match_count,
                context: None,
            },
            // Keep the opened file through context collection, even if its path is replaced.
            input: options.context_lines.is_some().then_some(scan.input),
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
    use std::fs;
    use w11term::ssh::health::log_snapshot::Header;

    #[test]
    fn context_uses_the_scanned_file_even_if_the_path_is_replaced() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("log.txt");
        let mut snapshot = Vec::new();
        Header::write_sftp_preamble(&mut snapshot, "user@server:22", "/var/log/app.log")?;
        snapshot.extend_from_slice(b"2026-11-01T10:30:00Z ERROR\noriginal detail\n");
        fs::write(&path, snapshot)?;
        let options = super::super::parse(
            "ERROR",
            &["--timeline", "--context", "1"].map(str::to_owned),
            super::super::BATCH_VERB,
        )?;
        let pattern = options.query.compile()?;
        let (file, matches) = search_file(&path, 1, &options, &pattern)?;
        fs::rename(&path, directory.path().join("moved.txt"))?;
        fs::write(&path, b"replacement log")?;

        let mut input = file.input.context("Missing context input")?;
        let line = matches.peek().context("Missing match")?.0.line;
        let blocks = read_context(
            &mut input,
            &file.report.coverage,
            &[line],
            1,
            options.timestamps,
        )?;
        assert_eq!(blocks[0].lines[1].line, 2);
        assert_eq!(blocks[0].lines[1].text, "original detail");
        assert!(!blocks[0].lines[1].matched);
        Ok(())
    }
}
