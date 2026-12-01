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
    ssh::health::log_snapshot::search::timeline::{Request, search},
    transcript,
};

pub(super) use w11term::ssh::health::log_snapshot::search::timeline::Key;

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
    write_timeline(paths, &request, pattern, stdout)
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
