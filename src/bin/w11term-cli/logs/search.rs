use crate::offline;
use anyhow::{Context, Result, bail, ensure};
use chrono::Local;
use serde::Serialize;
use std::{
    collections::HashSet,
    io::{BufWriter, Write},
    path::{self, Path, PathBuf},
    process::ExitCode,
};
use w11term::{
    sftp::TransferCancel,
    ssh::health::{
        log_snapshot::{
            archive::{Member, Side},
            comparison::message_key,
            grouping,
            search::{
                FileCoverage, SnapshotScan, TimeWindow,
                gaps::{GapReport, GapTracker},
            },
            text::{Query, TimestampFormat, log_line},
            timeline_report::{ContextBlock, MAX_CONTEXT_LINES, MAX_HITS, MAX_SOURCES},
        },
        parse_log_time,
    },
};

#[path = "search/timeline.rs"]
mod timeline;
pub(crate) use timeline::{
    CORRELATE_HELP, CORRELATE_VERB, MARKDOWN_HELP, MARKDOWN_VERB, RELINK_HELP, RELINK_VERB,
    RESUME_HELP, RESUME_VERB, correlate, export_markdown, relink, resume,
};

pub(crate) const VERB: &str = "search-ssh-log";
pub(crate) const HELP: &str = concat!(
    "w11term-cli search-ssh-log FILE [--side before|after] [--regex] [--match-case] [--whole-word] [--original-timestamps] ",
    "[--exact-message [--group-regex PATTERN | --clear-grouping]] ",
    "[--from TIME] [--before TIME] [--after-line N] [--limit N] [--context N] [--gaps] [--] TEXT\n",
    "Searches a saved SSH log offline and returns JSON with original line numbers. ",
    "For a .w11log comparison, choose --side before or --side after to search an embedded log. ",
    "Use --exact-message with a comparison row's message to find its original entries, using saved grouping by default. ",
    "The result limit defaults to 50 and accepts 1 through 200. ",
    "Use --context with 1 through 20 lines on each side of a match. ",
    "Use --gaps to rank the longest intervals between consecutive matching lines. ",
    "--from is inclusive, --before is exclusive, and an omitted offset uses Windows local time."
);
pub(crate) const BATCH_VERB: &str = "search-ssh-logs";
pub(crate) const BATCH_HELP: &str = concat!(
    "w11term-cli search-ssh-logs SNAPSHOT... [--regex] [--match-case] [--whole-word] [--original-timestamps] ",
    "[--from TIME] [--before TIME] [--limit N] [--context N] [--gaps | --timeline [--after-entry TOKEN] [--output-file PATH]] [--] TEXT\n",
    "Searches up to 32 saved SSH logs offline and reports each file's matches or error in input order. ",
    "Use --gaps for an independent gap ranking in each log. ",
    "With --timeline, the limit applies to the merged chronological result. ",
    "Use --output-file PATH with --timeline to save a reopenable report. ",
    "--from is inclusive, --before is exclusive, and an omitted offset uses Windows local time."
);
const DEFAULT_LIMIT: usize = 50;

struct Options {
    query: Query,
    side: Option<Side>,
    exact_message: bool,
    group_regex: Option<String>,
    clear_grouping: bool,
    timestamps: TimestampFormat,
    window: TimeWindow,
    after_line: usize,
    limit: usize,
    context_lines: Option<usize>,
    gaps: bool,
    timeline: bool,
    after_entry: Option<timeline::Key>,
    output_file: Option<PathBuf>,
}

fn parse(text: &str, flags: &[String], verb: &str) -> Result<Options> {
    let quoted = flags.last().is_some_and(|flag| flag == "--");
    ensure!(
        quoted || !text.starts_with("--"),
        "Provide text to find, using -- before text starting with --"
    );
    let mut options = Options {
        side: None,
        exact_message: false,
        group_regex: None,
        clear_grouping: false,
        query: Query {
            text: text.to_owned(),
            ..Query::default()
        },
        timestamps: TimestampFormat::Windows,
        window: TimeWindow::default(),
        after_line: 0,
        limit: DEFAULT_LIMIT,
        context_lines: None,
        gaps: false,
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
            "--gaps" => options.gaps = true,
            "--exact-message" if verb == VERB => options.exact_message = true,
            "--group-regex" if verb == VERB => {
                let pattern = flags
                    .next()
                    .filter(|value| !value.is_empty() && !value.starts_with("--"))
                    .context("--group-regex requires a grouping pattern")?;
                options.group_regex = Some(pattern.clone());
            }
            "--clear-grouping" if verb == VERB => options.clear_grouping = true,
            "--side" if verb == VERB => {
                options.side = Some(
                    flags
                        .next()
                        .context("--side requires before or after")?
                        .parse()?,
                );
            }
            "--regex" => options.query.regex = true,
            "--match-case" => options.query.match_case = true,
            "--whole-word" => options.query.whole_word = true,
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
    ensure!(
        options.exact_message || !text.is_empty(),
        "Provide text to find"
    );
    ensure!(
        options.exact_message || (options.group_regex.is_none() && !options.clear_grouping),
        "Grouping options require --exact-message"
    );
    ensure!(
        !options.exact_message
            || !(options.query.regex || options.query.match_case || options.query.whole_word),
        "--exact-message is case-sensitive and cannot be combined with --regex, --match-case or --whole-word"
    );
    ensure!(
        !options.clear_grouping || options.group_regex.is_none(),
        "Choose --group-regex or --clear-grouping"
    );
    options.window.validate()?;
    ensure!(
        !options.timeline || !options.gaps,
        "--gaps cannot be combined with --timeline"
    );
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
struct SearchReport {
    #[serde(skip_serializing_if = "Option::is_none")]
    exact_message: Option<ExactMessage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    archive: Option<Member>,
    #[serde(flatten)]
    coverage: FileCoverage,
    match_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    gaps: Option<GapReport>,
    next_after_line: Option<usize>,
    matches: Vec<Match>,
    #[serde(skip_serializing_if = "Option::is_none")]
    context: Option<Vec<ContextBlock>>,
}

#[derive(Serialize)]
struct ExactMessage {
    grouping_regex: Option<String>,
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
    let pattern = if options.exact_message {
        SearchPattern::ComparisonKey
    } else {
        SearchPattern::Display(options.query.compile().context("Invalid log search")?)
    };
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
    let pattern = SearchPattern::Display(pattern);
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

enum SearchPattern {
    Display(regex::Regex),
    ComparisonKey,
}

fn search_file(path: &Path, options: &Options, pattern: &SearchPattern) -> Result<SearchReport> {
    let cancel = TransferCancel::default();
    let (mut scan, archive) = match options.side {
        Some(side) => {
            let (scan, member) = SnapshotScan::open_archive(path, side, options.window, &cancel)?;
            (scan, Some(member))
        }
        None => (
            SnapshotScan::open(path, options.window, false, &cancel)?,
            None,
        ),
    };
    let exact_message = matches!(pattern, SearchPattern::ComparisonKey).then(|| ExactMessage {
        grouping_regex: if options.clear_grouping {
            None
        } else {
            options
                .group_regex
                .clone()
                .or_else(|| archive.as_ref()?.grouping_regex.clone())
        },
    });
    let grouping = exact_message
        .as_ref()
        .and_then(|mode| mode.grouping_regex.as_deref())
        .map(grouping::compile)
        .transpose()?;
    let mut match_count = 0;
    let mut matches = Vec::with_capacity(options.limit);
    let mut gaps = options.gaps.then(|| GapTracker::new(options.limit));
    let mut skipped = 0;
    while let Some(entry) = scan.next_entry()? {
        if entry.line <= options.after_line {
            continue;
        }
        // Compare the key before display escaping or Windows time conversion.
        if matches!(pattern, SearchPattern::ComparisonKey)
            && message_key(&String::from_utf8_lossy(entry.bytes), grouping.as_ref()).0
                != options.query.text
        {
            continue;
        }
        let text = log_line(entry.bytes);
        let text = options.timestamps.for_line(&text);
        if let SearchPattern::Display(pattern) = pattern
            && !pattern.is_match(&text)
        {
            continue;
        }
        match_count += 1;
        if let Some(tracker) = &mut gaps {
            if entry.oversized_before != skipped {
                tracker.interrupt();
                skipped = entry.oversized_before;
            }
            tracker.record(entry.line, entry.bytes);
        }
        if matches.len() < options.limit {
            matches.push(Match {
                line: entry.line,
                text: text.into_owned(),
            });
        }
    }
    let next_after_line = if match_count > matches.len() {
        matches.last().map(|entry| entry.line)
    } else {
        None
    };
    let context = if let Some(radius) = options.context_lines {
        let anchors: Vec<_> = matches.iter().map(|entry| entry.line).collect();
        Some(scan.context(&anchors, radius, options.timestamps)?)
    } else {
        None
    };
    Ok(SearchReport {
        exact_message,
        archive,
        coverage: scan.into_coverage(),
        match_count,
        gaps: gaps.map(GapTracker::finish),
        next_after_line,
        matches,
        context,
    })
}
