use super::{BatchOutput, Options};
use anyhow::Result;
use std::{
    io::{self, BufWriter, Write},
    path::{self, PathBuf},
    process::ExitCode,
};
use w11term::{
    control::{Reply, VERSION},
    sftp::TransferCancel,
    ssh::health::log_snapshot::search::timeline::{Page, Request, search},
    transcript,
};

pub(super) use w11term::ssh::health::log_snapshot::search::timeline::Key;

pub(super) fn run(
    paths: &[String],
    options: &Options,
    pattern: &regex::Regex,
    stdout: &mut dyn Write,
) -> Result<ExitCode> {
    if let Some(destination) = &options.output_file {
        let resolved = paths
            .iter()
            .map(path::absolute)
            .collect::<io::Result<Vec<_>>>()?;
        let mut ok = false;
        transcript::save_with(destination, false, |file| {
            let report = scan(&resolved, options, pattern)
                .map_err(io::Error::other)?
                .into_report(options.query.text.clone());
            ok = report.failed_files == 0;
            report.write(BufWriter::new(file))
        })?;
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
        return Ok(if ok {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        });
    }
    write_timeline(paths, options, pattern, stdout)
}

fn scan(paths: &[PathBuf], options: &Options, pattern: &regex::Regex) -> Result<Page> {
    let request = Request {
        timestamps: options.timestamps,
        window: options.window,
        limit: options.limit,
        context_lines: options.context_lines,
        after_entry: options.after_entry,
    };
    search(paths, &request, pattern, &TransferCancel::default())
}

fn write_timeline(
    paths: &[String],
    options: &Options,
    pattern: &regex::Regex,
    stdout: &mut dyn Write,
) -> Result<ExitCode> {
    let source_paths: Vec<_> = paths.iter().map(PathBuf::from).collect();
    let page = scan(&source_paths, options, pattern)?;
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
