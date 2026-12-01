use crate::offline;
use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use std::{
    collections::HashSet,
    io::{BufRead, BufReader, Seek, SeekFrom, Write},
    ops::RangeInclusive,
    path::Path,
};
use w11term::{
    sftp::TransferCancel,
    ssh::health::log_snapshot::{
        file::open_snapshot_file,
        text::{LINE_LIMIT, Query, TimestampFormat, log_line, read_line},
    },
};

pub(crate) const VERB: &str = "search-ssh-log";
pub(crate) const HELP: &str = concat!(
    "w11term-cli search-ssh-log SNAPSHOT [--regex] [--match-case] [--original-timestamps] ",
    "[--after-line N] [--limit N] [--context N] [--] TEXT\n",
    "Searches a saved SSH log offline and returns JSON with original line numbers. ",
    "The result limit defaults to 50 and accepts 1 through 200. ",
    "Use --context with 1 through 20 lines on each side of a match."
);
const DEFAULT_LIMIT: usize = 50;
const MAX_LIMIT: usize = 200;
const MAX_CONTEXT_LINES: usize = 20;
const CONTEXT_TEXT_LIMIT: usize = 2 * 1024;

struct Options<'a> {
    path: &'a Path,
    query: Query,
    timestamps: TimestampFormat,
    after_line: usize,
    limit: usize,
    context_lines: Option<usize>,
}

fn parse(args: &[String]) -> Result<Options<'_>> {
    let (path, rest) = args
        .split_first()
        .filter(|(path, _)| !path.is_empty() && !path.starts_with("--"))
        .context("Provide an SSH log snapshot path")?;
    let (text, flags) = rest.split_last().context("Provide text to find")?;
    let quoted = flags.last().is_some_and(|flag| flag == "--");
    ensure!(
        !text.is_empty() && (quoted || !text.starts_with("--")),
        "Provide text to find, using -- before text starting with --"
    );
    let mut options = Options {
        path: Path::new(path),
        query: Query {
            text: text.clone(),
            ..Query::default()
        },
        timestamps: TimestampFormat::Windows,
        after_line: 0,
        limit: DEFAULT_LIMIT,
        context_lines: None,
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
            "--after-line" => options.after_line = positive_integer()?,
            "--limit" => {
                options.limit = positive_integer()?;
                ensure!(
                    options.limit <= MAX_LIMIT,
                    "--limit cannot exceed {MAX_LIMIT}"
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
            _ => bail!("Unknown option {flag} for {VERB}"),
        }
    }
    Ok(options)
}

#[derive(Serialize)]
struct SearchReport {
    endpoint: String,
    source: String,
    dropped_lines: usize,
    shortened: bool,
    retained_lines: usize,
    oversized_lines: usize,
    match_count: usize,
    next_after_line: Option<usize>,
    matches: Vec<Match>,
    #[serde(skip_serializing_if = "Option::is_none")]
    context: Option<Vec<ContextBlock>>,
}

#[derive(Serialize)]
struct Match {
    line: usize,
    text: String,
}

#[derive(Serialize)]
struct ContextBlock {
    first_line: usize,
    last_line: usize,
    lines: Vec<ContextLine>,
}

#[derive(Serialize)]
struct ContextLine {
    line: usize,
    text: String,
    matched: bool,
    shortened: bool,
}

pub(crate) fn run(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let options = parse(args)?;
    let pattern = options.query.compile().context("Invalid log search")?;
    let (file, header) = open_snapshot_file(options.path)?;
    let mut reader = BufReader::with_capacity(LINE_LIMIT, file);
    reader.seek(SeekFrom::Start(header.body_offset))?;

    let mut report = SearchReport {
        endpoint: header.endpoint,
        source: header.source,
        dropped_lines: header.dropped,
        shortened: header.shortened,
        retained_lines: 0,
        oversized_lines: 0,
        match_count: 0,
        next_after_line: None,
        matches: Vec::with_capacity(options.limit),
        context: None,
    };
    let cancel = TransferCancel::default();
    let mut bytes = Vec::new();
    while !reader.fill_buf()?.is_empty() {
        report.retained_lines += 1;
        let line = header
            .dropped
            .checked_add(report.retained_lines)
            .context("The SSH log snapshot line count is out of range")?;
        if read_line(&mut reader, &mut bytes, LINE_LIMIT, &cancel)? {
            report.oversized_lines += 1;
            continue;
        }
        if line <= options.after_line {
            continue;
        }
        let text = log_line(&bytes);
        let text = options.timestamps.for_line(&text);
        if pattern.is_match(&text) {
            report.match_count += 1;
            if report.matches.len() < options.limit {
                report.matches.push(Match {
                    line,
                    text: text.into_owned(),
                });
            }
        }
    }
    if report.match_count > report.matches.len() {
        report.next_after_line = report.matches.last().map(|entry| entry.line);
    }
    if let Some(radius) = options.context_lines {
        reader.seek(SeekFrom::Start(header.body_offset))?;
        report.context = Some(read_context(
            &mut reader,
            &report,
            radius,
            options.timestamps,
            &cancel,
        )?);
    }
    offline::write_reply(stdout, report)
}

fn context_ranges(report: &SearchReport, radius: usize) -> Vec<RangeInclusive<usize>> {
    let mut ranges: Vec<RangeInclusive<usize>> = Vec::new();
    // The initial scan has already checked the last original line number.
    let last = report.dropped_lines + report.retained_lines;
    for entry in &report.matches {
        let start = entry
            .line
            .saturating_sub(radius)
            .max(report.dropped_lines + 1);
        let end = entry.line.saturating_add(radius).min(last);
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
    reader: &mut impl BufRead,
    report: &SearchReport,
    radius: usize,
    timestamps: TimestampFormat,
    cancel: &TransferCancel,
) -> Result<Vec<ContextBlock>> {
    let mut context = Vec::new();
    let mut bytes = Vec::new();
    let mut consumed = report.dropped_lines;
    for range in context_ranges(report, radius) {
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
            let shortened = clipped || text.len() > CONTEXT_TEXT_LIMIT;
            let text = if shortened {
                let limit = (CONTEXT_TEXT_LIMIT - '…'.len_utf8()).min(text.len());
                format!("{}…", &text[..text.floor_char_boundary(limit)])
            } else {
                text.into_owned()
            };
            let matched = report
                .matches
                .binary_search_by_key(&line, |entry| entry.line)
                .is_ok();
            lines.push(ContextLine {
                line,
                text,
                matched,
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
