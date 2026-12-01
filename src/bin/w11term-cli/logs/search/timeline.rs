use super::{BatchOutput, Options};
use anyhow::Result;
use std::{
    io::{self, Write},
    path::{self, PathBuf},
    process::ExitCode,
};
use w11term::{
    control::{Reply, VERSION},
    sftp::TransferCancel,
    ssh::health::log_snapshot::{
        search::timeline::{Request, search},
        timeline_report::FORMAT,
    },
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
    let request = Request {
        timestamps: options.timestamps,
        window: options.window,
        limit: options.limit,
        context_lines: options.context_lines,
        after_entry: options.after_entry,
    };
    let source_paths: Vec<_> = paths.iter().map(PathBuf::from).collect();
    let page = search(&source_paths, &request, pattern, &TransferCancel::default())?;
    let mut output = BatchOutput::new(stdout)?;
    for (path, (_, file)) in paths.iter().zip(page.files) {
        output.file(path, file.map(|file| (file.match_count, file)))?;
    }
    output.finish(|output, _| {
        if options.output_file.is_some() {
            output.write_all(br#","format":"#)?;
            serde_json::to_writer(&mut *output, FORMAT)?;
            output.write_all(br#","query":"#)?;
            serde_json::to_writer(&mut *output, &options.query.text)?;
        }
        output.write_all(br#","timeline":"#)?;
        serde_json::to_writer(&mut *output, &page.hits)?;
        output.write_all(br#","next_after_entry":"#)?;
        serde_json::to_writer(&mut *output, &page.next.map(Key::token))?;
        Ok(())
    })
}
