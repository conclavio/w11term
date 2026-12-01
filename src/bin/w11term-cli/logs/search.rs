use crate::offline;
use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, Local, Utc};
use serde::Serialize;
use std::{
    collections::HashSet,
    fs::File,
    io::{BufRead, BufReader, BufWriter, Seek, SeekFrom, Write},
    ops::RangeInclusive,
    path::{self, Path, PathBuf},
    process::ExitCode,
};
use w11term::{
    sftp::TransferCancel,
    ssh::health::{
        log_snapshot::{
            context::excerpt_text,
            file::open_snapshot_file,
            text::{LINE_LIMIT, Query, TimestampFormat, leading_timestamp, log_line, read_line},
            timeline_report::{
                ContextBlock, ContextLine, MAX_CONTEXT_LINES, MAX_HITS, MAX_SOURCES,
            },
        },
        parse_log_time,
    },
};

#[path = "search/timeline.rs"]
mod timeline;

pub(crate) const VERB: &str = "search-ssh-log";
pub(crate) const HELP: &str = concat!(
    "w11term-cli search-ssh-log SNAPSHOT [--regex] [--match-case] [--original-timestamps] ",
    "[--from TIME] [--before TIME] [--after-line N] [--limit N] [--context N] [--] TEXT\n",
    "Searches a saved SSH log offline and returns JSON with original line numbers. ",
    "The result limit defaults to 50 and accepts 1 through 200. ",
    "Use --context with 1 through 20 lines on each side of a match. ",
    "--from is inclusive, --before is exclusive, and an omitted offset uses Windows local time."
);
pub(crate) const BATCH_VERB: &str = "search-ssh-logs";
pub(crate) const BATCH_HELP: &str = concat!(
    "w11term-cli search-ssh-logs SNAPSHOT... [--regex] [--match-case] [--original-timestamps] ",
    "[--from TIME] [--before TIME] [--limit N] [--context N] [--timeline [--after-entry TOKEN] [--output-file PATH]] [--] TEXT\n",
    "Searches up to 32 saved SSH logs offline and reports each file's matches or error in input order. ",
    "With --timeline, the limit applies to the merged chronological result. ",
    "Use --output-file PATH with --timeline to save a reopenable report. ",
    "--from is inclusive, --before is exclusive, and an omitted offset uses Windows local time."
);
const DEFAULT_LIMIT: usize = 50;

struct Options {
    query: Query,
    timestamps: TimestampFormat,
    window: TimeWindow,
    after_line: usize,
    limit: usize,
    context_lines: Option<usize>,
    timeline: bool,
    after_entry: Option<timeline::Key>,
    output_file: Option<PathBuf>,
}

#[derive(Clone, Copy, Default)]
struct TimeWindow {
    from: Option<DateTime<Utc>>,
    before: Option<DateTime<Utc>>,
}

impl TimeWindow {
    fn coverage(self) -> TimeCoverage {
        TimeCoverage {
            from: self.from.map(local_time),
            before: self.before.map(local_time),
            lines_in_window: 0,
            untimestamped_lines: 0,
        }
    }

    fn contains(&self, instant: DateTime<Utc>) -> bool {
        self.from.is_none_or(|from| instant >= from)
            && self.before.is_none_or(|before| instant < before)
    }
}

fn local_time(instant: DateTime<Utc>) -> String {
    instant.with_timezone(&Local).to_rfc3339()
}

fn parse(text: &str, flags: &[String], verb: &str) -> Result<Options> {
    let quoted = flags.last().is_some_and(|flag| flag == "--");
    ensure!(
        !text.is_empty() && (quoted || !text.starts_with("--")),
        "Provide text to find, using -- before text starting with --"
    );
    let mut options = Options {
        query: Query {
            text: text.to_owned(),
            ..Query::default()
        },
        timestamps: TimestampFormat::Windows,
        window: TimeWindow::default(),
        after_line: 0,
        limit: DEFAULT_LIMIT,
        context_lines: None,
        timeline: false,
        after_entry: None,
        output_file: None,
    };
    let mut seen = HashSet::new();
    let mut flags = flags[..flags.len() - usize::from(quoted)].iter();
    while let Some(flag) = flags.next() {
        ensure!(seen.insert(flag), "Specify {flag} only once");
        let mut positive_integer = || {
            flags
                .next()
                .and_then(|value| value.parse::<usize>().ok())
                .filter(|&value| value != 0)
                .with_context(|| format!("{flag} requires a positive integer"))
        };
        match flag.as_str() {
            "--regex" => options.query.regex = true,
            "--match-case" => options.query.match_case = true,
            "--original-timestamps" => options.timestamps = TimestampFormat::Server,
            "--from" | "--before" => {
                let value = flags
                    .next()
                    .filter(|value| !value.is_empty() && !value.starts_with("--"))
                    .with_context(|| format!("{flag} requires a date and time"))?;
                let instant = parse_log_time(value, &Local)
                    .with_context(|| format!("Invalid {flag} timestamp"))?;
                if flag == "--from" {
                    options.window.from = Some(instant);
                } else {
                    options.window.before = Some(instant);
                }
            }
            "--after-line" if verb == VERB => options.after_line = positive_integer()?,
            "--after-line" => bail!("Use {VERB} with one snapshot to resume from --after-line"),
            "--timeline" if verb == BATCH_VERB => options.timeline = true,
            "--after-entry" if verb == BATCH_VERB => {
                let value = flags
                    .next()
                    .context("--after-entry requires a timeline cursor")?;
                options.after_entry = Some(timeline::Key::parse(value)?);
            }
            "--limit" => {
                options.limit = positive_integer()?;
                ensure!(
                    options.limit <= MAX_HITS,
                    "--limit cannot exceed {MAX_HITS}"
                );
            }
            "--context" => {
                let radius = positive_integer()?;
                ensure!(
                    radius <= MAX_CONTEXT_LINES,
                    "--context cannot exceed {MAX_CONTEXT_LINES} lines per side"
                );
                options.context_lines = Some(radius);
            }
            "--output-file" if verb == BATCH_VERB => {
                let value = flags
                    .next()
                    .filter(|value| !value.is_empty() && !value.starts_with("--"))
                    .context("--output-file requires a destination path")?;
                options.output_file = Some(path::absolute(value)?);
            }
            _ => bail!("Unknown option {flag} for {verb}"),
        }
    }
    if let (Some(from), Some(before)) = (options.window.from, options.window.before) {
        ensure!(from < before, "--from must be earlier than --before");
    }
    ensure!(
        options.timeline || options.after_entry.is_none(),
        "--after-entry requires --timeline"
    );
    ensure!(
        options.timeline || options.output_file.is_none(),
        "--output-file requires --timeline"
    );
    Ok(options)
}

#[derive(Serialize)]
struct FileCoverage {
    endpoint: String,
    source: String,
    dropped_lines: usize,
    shortened: bool,
    retained_lines: usize,
    oversized_lines: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    time_window: Option<TimeCoverage>,
}

#[derive(Serialize)]
struct SearchReport {
    #[serde(flatten)]
    coverage: FileCoverage,
    match_count: usize,
    next_after_line: Option<usize>,
    matches: Vec<Match>,
    #[serde(skip_serializing_if = "Option::is_none")]
    context: Option<Vec<ContextBlock>>,
}

#[derive(Serialize)]
struct TimeCoverage {
    from: Option<String>,
    before: Option<String>,
    lines_in_window: usize,
    untimestamped_lines: usize,
}

#[derive(Serialize)]
struct Match {
    line: usize,
    text: String,
}

pub(crate) fn run(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let (path, rest) = args
        .split_first()
        .filter(|(path, _)| !path.is_empty() && !path.starts_with("--"))
        .context("Provide an SSH log snapshot path")?;
    let (text, flags) = rest.split_last().context("Provide text to find")?;
    let options = parse(text, flags, VERB)?;
    let pattern = options.query.compile().context("Invalid log search")?;
    offline::write_reply(stdout, search_file(Path::new(path), &options, &pattern)?)
}

#[derive(Serialize)]
#[serde(untagged)]
enum FileReport<'a, T> {
    Searched {
        path: &'a str,
        #[serde(flatten)]
        report: T,
    },
    Failed {
        path: &'a str,
        error: String,
    },
}

pub(crate) fn run_batch(args: &[String], stdout: &mut dyn Write) -> Result<ExitCode> {
    let (text, inputs) = args.split_last().context("Provide text to find")?;
    let option_start = inputs
        .iter()
        .position(|arg| arg.starts_with("--"))
        .unwrap_or(inputs.len());
    let (paths, flags) = inputs.split_at(option_start);
    ensure!(
        !paths.is_empty() && paths.iter().all(|path| !path.is_empty()),
        "Provide SSH log snapshot paths before the search options"
    );
    ensure!(
        paths.len() <= MAX_SOURCES,
        "Search up to {MAX_SOURCES} SSH log snapshots per command"
    );
    let options = parse(text, flags, BATCH_VERB)?;
    let pattern = options.query.compile().context("Invalid log search")?;
    if options.timeline {
        return timeline::run(paths, &options, &pattern, stdout);
    }

    let mut output = BatchOutput::new(stdout)?;
    for path in paths {
        let result = search_file(Path::new(path), &options, &pattern)
            .map(|report| (report.match_count, report));
        output.file(path, result)?;
    }
    output.finish(|_, _| Ok(()))
}

struct BatchOutput<'a> {
    output: BufWriter<&'a mut dyn Write>,
    match_count: u64,
    failed_files: usize,
    written: bool,
}

impl<'a> BatchOutput<'a> {
    fn new(stdout: &'a mut dyn Write) -> Result<Self> {
        // Serialize one file at a time, including when a result has context.
        let mut output = BufWriter::new(stdout);
        let version = w11term::control::VERSION;
        write!(output, r#"{{"version":{version},"result":{{"files":["#)?;
        Ok(Self {
            output,
            match_count: 0,
            failed_files: 0,
            written: false,
        })
    }

    fn file(&mut self, path: &str, result: Result<(usize, impl Serialize)>) -> Result<()> {
        let file = match result {
            Ok((matches, report)) => {
                self.match_count += matches as u64;
                FileReport::Searched { path, report }
            }
            Err(error) => {
                self.failed_files += 1;
                FileReport::Failed {
                    path,
                    error: format!("{error:#}"),
                }
            }
        };
        if self.written {
            self.output.write_all(b",")?;
        }
        serde_json::to_writer(&mut self.output, &file)?;
        self.written = true;
        Ok(())
    }

    fn finish(mut self, extra: impl FnOnce(&mut dyn Write, u64) -> Result<()>) -> Result<ExitCode> {
        let Self {
            ref mut output,
            match_count,
            failed_files,
            ..
        } = self;
        write!(
            output,
            r#"],"match_count":{match_count},"failed_files":{failed_files}"#
        )?;
        extra(output, match_count)?;
        let ok = failed_files == 0;
        write!(output, r#"}},"ok":{ok}"#)?;
        if !ok {
            output
                .write_all(br#","error":"One or more SSH log snapshots could not be searched""#)?;
        }
        writeln!(output, "}}")?;
        output.flush()?;
        Ok(if ok {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        })
    }
}

struct SnapshotInput {
    reader: BufReader<File>,
    body_offset: u64,
    cancel: TransferCancel,
}

struct SnapshotScan {
    input: SnapshotInput,
    bytes: Vec<u8>,
    window: TimeWindow,
    coverage: FileCoverage,
}

struct Entry<'a> {
    line: usize,
    instant: Option<DateTime<Utc>>,
    bytes: &'a [u8],
}

impl SnapshotScan {
    fn open(path: &Path, window: TimeWindow, timestamp_required: bool) -> Result<Self> {
        let (file, header) = open_snapshot_file(path)?;
        let mut reader = BufReader::with_capacity(LINE_LIMIT, file);
        reader.seek(SeekFrom::Start(header.body_offset))?;
        Ok(Self {
            input: SnapshotInput {
                reader,
                body_offset: header.body_offset,
                cancel: TransferCancel::default(),
            },
            bytes: Vec::new(),
            window,
            coverage: FileCoverage {
                endpoint: header.endpoint,
                source: header.source,
                dropped_lines: header.dropped,
                shortened: header.shortened,
                retained_lines: 0,
                oversized_lines: 0,
                time_window: (timestamp_required
                    || window.from.is_some()
                    || window.before.is_some())
                .then(|| window.coverage()),
            },
        })
    }

    fn next(&mut self) -> Result<Option<Entry<'_>>> {
        let SnapshotInput { reader, cancel, .. } = &mut self.input;
        while !reader.fill_buf()?.is_empty() {
            self.coverage.retained_lines += 1;
            let line = self
                .coverage
                .dropped_lines
                .checked_add(self.coverage.retained_lines)
                .context("The SSH log snapshot line count is out of range")?;
            let oversized = read_line(reader, &mut self.bytes, LINE_LIMIT, cancel)?;
            self.coverage.oversized_lines += usize::from(oversized);
            let instant = if let Some(coverage) = &mut self.coverage.time_window {
                let Some(stamp) = leading_timestamp(&self.bytes).map(|stamp| stamp.to_utc()) else {
                    coverage.untimestamped_lines += 1;
                    continue;
                };
                if !self.window.contains(stamp) {
                    continue;
                }
                coverage.lines_in_window += 1;
                Some(stamp)
            } else {
                None
            };
            if !oversized {
                return Ok(Some(Entry {
                    line,
                    instant,
                    bytes: &self.bytes,
                }));
            }
        }
        Ok(None)
    }
}

fn search_file(path: &Path, options: &Options, pattern: &regex::Regex) -> Result<SearchReport> {
    let mut scan = SnapshotScan::open(path, options.window, false)?;
    let mut match_count = 0;
    let mut matches = Vec::with_capacity(options.limit);
    while let Some(entry) = scan.next()? {
        if entry.line <= options.after_line {
            continue;
        }
        let text = log_line(entry.bytes);
        let text = options.timestamps.for_line(&text);
        if pattern.is_match(&text) {
            match_count += 1;
            if matches.len() < options.limit {
                matches.push(Match {
                    line: entry.line,
                    text: text.into_owned(),
                });
            }
        }
    }
    let next_after_line = if match_count > matches.len() {
        matches.last().map(|entry| entry.line)
    } else {
        None
    };
    let context = if let Some(radius) = options.context_lines {
        let anchors: Vec<_> = matches.iter().map(|entry| entry.line).collect();
        Some(read_context(
            &mut scan.input,
            &scan.coverage,
            &anchors,
            radius,
            options.timestamps,
        )?)
    } else {
        None
    };
    Ok(SearchReport {
        coverage: scan.coverage,
        match_count,
        next_after_line,
        matches,
        context,
    })
}

// Anchors are original line numbers in ascending order.
fn context_ranges(
    coverage: &FileCoverage,
    anchors: &[usize],
    radius: usize,
) -> Vec<RangeInclusive<usize>> {
    let mut ranges: Vec<RangeInclusive<usize>> = Vec::new();
    // The initial scan has already checked the last original line number.
    let last = coverage.dropped_lines + coverage.retained_lines;
    for &line in anchors {
        let start = line.saturating_sub(radius).max(coverage.dropped_lines + 1);
        let end = line.saturating_add(radius).min(last);
        if let Some(previous) = ranges.last_mut()
            && start <= previous.end().saturating_add(1)
        {
            *previous = *previous.start()..=end;
        } else {
            ranges.push(start..=end);
        }
    }
    ranges
}

fn read_context(
    input: &mut SnapshotInput,
    coverage: &FileCoverage,
    anchors: &[usize],
    radius: usize,
    timestamps: TimestampFormat,
) -> Result<Vec<ContextBlock>> {
    if anchors.is_empty() {
        return Ok(Vec::new());
    }
    let SnapshotInput {
        reader,
        body_offset,
        cancel,
    } = input;
    reader.seek(SeekFrom::Start(*body_offset))?;
    let mut context = Vec::new();
    let mut bytes = Vec::new();
    let mut consumed = coverage.dropped_lines;
    for range in context_ranges(coverage, anchors, radius) {
        let (first_line, last_line) = range.clone().into_inner();
        for _ in consumed..first_line - 1 {
            read_line(reader, &mut bytes, 0, cancel)?;
        }
        let mut lines = Vec::with_capacity(last_line - first_line + 1);
        for line in range {
            ensure!(
                !reader.fill_buf()?.is_empty(),
                "The captured log context is unavailable"
            );
            let clipped = read_line(reader, &mut bytes, LINE_LIMIT, cancel)?;
            let text = log_line(&bytes);
            let text = timestamps.for_line(&text);
            let (text, shortened) = excerpt_text(&text, clipped);
            lines.push(ContextLine {
                line,
                text,
                matched: anchors.binary_search(&line).is_ok(),
                shortened,
            });
        }
        context.push(ContextBlock {
            first_line,
            last_line,
            lines,
        });
        consumed = last_line;
    }
    Ok(context)
}
