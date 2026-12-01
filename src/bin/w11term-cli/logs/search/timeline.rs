use super::{BatchOutput, DEFAULT_LIMIT, Options};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    io::{self, BufWriter, Write},
    path::{self, Path, PathBuf},
    process::ExitCode,
};
use w11term::{
    control::{Reply, VERSION},
    sftp::TransferCancel,
    ssh::health::log_snapshot::{
        search::timeline::{Request, search},
        timeline_report::{MAX_HITS, Report},
    },
    transcript,
};

pub(super) use w11term::ssh::health::log_snapshot::search::timeline::Key;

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
