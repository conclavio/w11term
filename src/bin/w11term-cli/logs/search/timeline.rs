use super::{BatchOutput, DEFAULT_LIMIT, Options};
use crate::offline;
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    io::{self, BufWriter, Write},
    num::NonZeroUsize,
    path::{self, Path, PathBuf},
    process::ExitCode,
};
use w11term::{
    control::{Reply, VERSION},
    sftp::TransferCancel,
    ssh::health::log_snapshot::{
        search::timeline::{Request, search},
        timeline_report::{MAX_HITS, MAX_SOURCES, Report},
    },
    transcript,
};

pub(super) use w11term::ssh::health::log_snapshot::search::timeline::Key;

pub(crate) const CORRELATE_VERB: &str = "correlate-ssh-log-timeline";
pub(crate) const CORRELATE_HELP: &str = concat!(
    "w11term-cli correlate-ssh-log-timeline REPORT --entry N [--format json|markdown] [--output-file PATH]\n",
    "Checks every saved source at the displayed timeline entry's timestamp. ",
    "Reports the earliest timestamped entry at or after that time for each source. ",
    "The output defaults to JSON."
);

pub(crate) fn correlate(args: &[String], stdout: &mut dyn Write) -> Result<ExitCode> {
    let [input, flags @ ..] = args else {
        bail!("{CORRELATE_HELP}")
    };
    let (mut entry, mut markdown, mut destination) = (None, None, None);
    for pair in flags.chunks(2) {
        let [flag, value] = pair else {
            bail!("{} requires a value", pair[0])
        };
        match flag.as_str() {
            "--entry" => {
                ensure!(entry.is_none(), "Specify --entry only once");
                entry = Some(
                    value
                        .parse::<NonZeroUsize>()
                        .context("--entry requires a positive timeline entry number")?,
                );
            }
            "--format" => {
                ensure!(markdown.is_none(), "Specify --format only once");
                markdown = Some(match value.as_str() {
                    "markdown" => true,
                    "json" => false,
                    _ => bail!("--format requires json or markdown"),
                });
            }
            "--output-file" => {
                ensure!(destination.is_none(), "Specify --output-file only once");
                ensure!(
                    !value.is_empty(),
                    "--output-file requires a destination path"
                );
                destination = Some(path::absolute(value)?);
            }
            _ => bail!("Unknown option {flag} for {CORRELATE_VERB}"),
        }
    }
    let entry = entry.context("Specify a timeline entry with --entry N")?;
    let markdown = markdown.unwrap_or_default();
    let report = Report::open(Path::new(input))?;
    let correlation = report.correlate_entry(entry, &TransferCancel::default())?;
    let ok = !correlation.has_unavailable_sources();
    let mut reply = Reply {
        version: VERSION,
        ok,
        result: if markdown {
            None
        } else {
            Some(serde_json::to_value(&correlation)?)
        },
        error: (!ok).then(|| {
            "Some SSH log timeline sources were unavailable. See the source results.".into()
        }),
    };
    let write = |output: &mut dyn Write| {
        if markdown {
            correlation.write_markdown(BufWriter::new(output))
        } else {
            write_correlation_reply(output, &reply)
        }
    };
    if let Some(path) = destination {
        transcript::save_with(&path, false, |file| write(file))?;
        reply.result = Some(json!({ "path": path }));
        write_correlation_reply(stdout, &reply)?;
    } else {
        write(stdout)?;
    }
    Ok(ExitCode::from(u8::from(!ok)))
}

fn write_correlation_reply(output: &mut dyn Write, reply: &Reply) -> io::Result<()> {
    serde_json::to_writer(&mut *output, reply).map_err(io::Error::other)?;
    writeln!(output)?;
    output.flush()
}

pub(crate) const MARKDOWN_VERB: &str = "export-ssh-log-timeline-markdown";
pub(crate) const MARKDOWN_HELP: &str = concat!(
    "w11term-cli export-ssh-log-timeline-markdown REPORT [--filter QUERY] [--output-file PATH]\n",
    "Exports a saved timeline as Markdown. ",
    "--filter uses the Windows viewer's query syntax and includes only matching entries and their sources."
);

pub(crate) fn export_markdown(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let (input, flags) = args
        .split_first()
        .filter(|(input, _)| !input.is_empty())
        .context("Provide a saved SSH log timeline report path")?;
    let mut query = None;
    let mut output = None;
    let mut flags = flags.iter().map(String::as_str);
    while let Some(flag) = flags.next() {
        let slot = match flag {
            "--filter" => &mut query,
            "--output-file" => &mut output,
            _ => bail!("Unknown option {flag} for {MARKDOWN_VERB}"),
        };
        ensure!(slot.is_none(), "Specify {flag} only once");
        let value = flags
            .next()
            .filter(|value| {
                !value.trim().is_empty() && !matches!(*value, "--filter" | "--output-file")
            })
            .with_context(|| format!("{flag} requires a value"))?;
        *slot = Some(value);
    }
    let report = Report::open(Path::new(input))?;
    let selection = query
        .map(|query| {
            report
                .matching_entries(query)
                .context("--filter requires search terms")
                .map(|entries| (query, entries))
        })
        .transpose()?;
    offline::write_report(stdout, output, |file| {
        let output = BufWriter::new(file);
        match selection {
            Some((query, entries)) => report.write_filtered_markdown(output, query, &entries),
            None => report.write_markdown(output),
        }
    })
}

pub(crate) const RESUME_VERB: &str = "resume-ssh-log-timeline";
pub(crate) const RESUME_HELP: &str = concat!(
    "w11term-cli resume-ssh-log-timeline REPORT [--limit N] [--output-file PATH]\n",
    "Continues a saved SSH log search using its stored filters and source order. ",
    "The limit defaults to 50 and accepts 1 through 200. ",
    "Writes a versioned JSON report or saves it to a new file and prints a JSON receipt."
);

pub(crate) fn resume(args: &[String], stdout: &mut dyn Write) -> Result<ExitCode> {
    let (input, flags) = args
        .split_first()
        .filter(|(input, _)| !input.is_empty() && !input.starts_with("--"))
        .context("Provide a saved SSH log timeline report path")?;
    let mut limit = None;
    let mut destination = None;
    let mut flags = flags.iter();
    while let Some(flag) = flags.next() {
        match flag.as_str() {
            "--limit" => {
                ensure!(limit.is_none(), "Specify --limit only once");
                let value = flags
                    .next()
                    .and_then(|value| value.parse::<usize>().ok())
                    .filter(|&value| value > 0)
                    .context("--limit requires a positive integer")?;
                ensure!(value <= MAX_HITS, "--limit cannot exceed {MAX_HITS}");
                limit = Some(value);
            }
            "--output-file" => {
                ensure!(destination.is_none(), "Specify --output-file only once");
                let value = flags
                    .next()
                    .filter(|value| !value.is_empty() && !value.starts_with("--"))
                    .context("--output-file requires a destination path")?;
                destination = Some(path::absolute(value)?);
            }
            _ => bail!("Unknown option {flag} for {RESUME_VERB}"),
        }
    }
    let saved = Report::open(Path::new(input))?;
    let page = saved.continue_page(limit.unwrap_or(DEFAULT_LIMIT), &TransferCancel::default())?;
    let ok = page.failed_files == 0;
    if let Some(destination) = &destination {
        transcript::save_with(destination, false, |file| page.write(BufWriter::new(file)))?;
        return write_saved_reply(
            stdout,
            ok,
            json!({
                "path": destination,
                "returned_hits": page.timeline.len(),
                "has_more": page.next_after_entry.is_some(),
            }),
        );
    }
    page.write(BufWriter::new(stdout))?;
    Ok(ExitCode::from(u8::from(!ok)))
}

pub(crate) const RELINK_VERB: &str = "relink-ssh-log-timeline";
pub(crate) const RELINK_HELP: &str = concat!(
    "w11term-cli relink-ssh-log-timeline REPORT --source INDEX SNAPSHOT ",
    "[--source INDEX SNAPSHOT ...] --output-file PATH\n",
    "Locates moved snapshots using the report's zero-based file indices. ",
    "Verifies each replacement and writes a new report with the updated paths."
);

pub(crate) fn relink(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let (input, flags) = args
        .split_first()
        .filter(|(input, _)| !input.is_empty() && !input.starts_with("--"))
        .context("Provide a saved SSH log timeline report path")?;
    let mut sources = Vec::new();
    let mut destination = None;
    let mut flags = flags.iter();
    while let Some(flag) = flags.next() {
        match flag.as_str() {
            "--source" => {
                let index = flags
                    .next()
                    .and_then(|index| index.parse::<usize>().ok())
                    .context("--source requires a zero-based file index and a snapshot path")?;
                let snapshot = flags
                    .next()
                    .filter(|value| !value.is_empty() && !value.starts_with("--"))
                    .context("--source requires a snapshot path after the file index")?;
                ensure!(
                    sources.len() < MAX_SOURCES,
                    "Relink up to {MAX_SOURCES} sources at once"
                );
                sources.push((index, path::absolute(snapshot)?));
            }
            "--output-file" => {
                ensure!(destination.is_none(), "Specify --output-file only once");
                let path = flags
                    .next()
                    .filter(|value| !value.is_empty() && !value.starts_with("--"))
                    .context("--output-file requires a destination path")?;
                destination = Some(path::absolute(path)?);
            }
            _ => bail!("Unknown option {flag} for {RELINK_VERB}"),
        }
    }
    ensure!(
        !sources.is_empty(),
        "Provide one or more --source INDEX SNAPSHOT replacements"
    );
    let destination = destination.context("Provide --output-file for the relinked report")?;
    let report = Report::open(Path::new(input))?;
    let relinked = report.relinked_sources(&sources, &TransferCancel::default())?;
    transcript::save_with(&destination, false, |file| {
        relinked.write(BufWriter::new(file))
    })?;
    let sources: Vec<_> = sources
        .iter()
        .map(|(index, path)| {
            json!({
                "file_index": index,
                "path": path,
            })
        })
        .collect();
    offline::write_reply(
        stdout,
        json!({
            "path": destination,
            "sources": sources,
            "has_more": relinked.continuation().is_some(),
            "failed_files": relinked.failed_files,
        }),
    )
}

pub(super) fn run(
    paths: &[String],
    options: &Options,
    pattern: &regex::Regex,
    stdout: &mut dyn Write,
) -> Result<ExitCode> {
    let request = Request {
        timestamps: options.timestamps,
        window: options.window,
        limit: options.limit,
        context_lines: options.context_lines,
        after_entry: options.after_entry,
        verify_after_entry: false,
    };
    if let Some(destination) = &options.output_file {
        let resolved = paths
            .iter()
            .map(path::absolute)
            .collect::<io::Result<Vec<_>>>()?;
        let mut ok = false;
        transcript::save_with(destination, false, |file| {
            let report = search(&resolved, &request, pattern, &TransferCancel::default())
                .map_err(io::Error::other)?
                .into_report(&options.query, &request, 0);
            ok = report.failed_files == 0;
            report.write(BufWriter::new(file))
        })?;
        return write_saved_reply(stdout, ok, json!({ "path": destination }));
    }
    write_timeline(paths, &request, pattern, stdout)
}

fn write_saved_reply(stdout: &mut dyn Write, ok: bool, result: Value) -> Result<ExitCode> {
    serde_json::to_writer(
        &mut *stdout,
        &Reply {
            version: VERSION,
            ok,
            result: Some(result),
            error: (!ok).then(|| "Saved a partial timeline report. See its file errors.".into()),
        },
    )?;
    writeln!(stdout)?;
    stdout.flush()?;
    Ok(ExitCode::from(u8::from(!ok)))
}

fn write_timeline(
    paths: &[String],
    request: &Request,
    pattern: &regex::Regex,
    stdout: &mut dyn Write,
) -> Result<ExitCode> {
    let source_paths: Vec<_> = paths.iter().map(PathBuf::from).collect();
    let page = search(&source_paths, request, pattern, &TransferCancel::default())?;
    let mut output = BatchOutput::new(stdout)?;
    for (path, (_, file)) in paths.iter().zip(page.files) {
        output.file(path, file.map(|file| (file.match_count, file)))?;
    }
    output.finish(|output, _| {
        output.write_all(br#","timeline":"#)?;
        serde_json::to_writer(&mut *output, &page.hits)?;
        output.write_all(br#","next_after_entry":"#)?;
        serde_json::to_writer(&mut *output, &page.next.map(Key::token))?;
        Ok(())
    })
}
