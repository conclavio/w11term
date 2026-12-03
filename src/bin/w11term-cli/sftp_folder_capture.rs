use anyhow::{Context, Result, bail, ensure};
use std::{collections::BTreeMap, path};
use w11term::{
    control::{Request, SftpFolderSelection},
    sftp::DEFAULT_TIMEOUT,
};

pub(super) const VERB: &str = "compare-sftp-folders";
pub(super) const HELP: &str = concat!(
    "w11term-cli [--pid PID] compare-sftp-folders --reference-pane ID --reference-root REMOTE ",
    "--current-pane ID --current-root REMOTE --output-file PATH ",
    "[--reference-connection-generation N] [--current-connection-generation N] ",
    "[--verify-sha256 RELATIVE]... [--timeout SECONDS]"
);

pub(super) fn parse(args: impl Iterator<Item = String>) -> Result<Request> {
    let mut args = args.peekable();
    let mut options = BTreeMap::new();
    let mut sha256_paths = Vec::new();
    while let Some(flag) = args.next() {
        let value = args
            .next_if(|value| !value.is_empty())
            .with_context(|| format!("{flag} requires a value"))?;
        match flag.as_str() {
            "--verify-sha256" => sha256_paths.push(value),
            "--reference-pane"
            | "--reference-root"
            | "--reference-connection-generation"
            | "--current-pane"
            | "--current-root"
            | "--current-connection-generation"
            | "--timeout"
            | "--output-file" => {
                ensure!(
                    options.insert(flag.clone(), value).is_none(),
                    "Specify {flag} only once"
                );
            }
            _ => bail!("Unknown option {flag} for {VERB}"),
        }
    }
    let reference = source(&mut options, "reference")?;
    let current = source(&mut options, "current")?;
    let output_file = options
        .remove("--output-file")
        .context("Provide --output-file")?;
    let timeout_seconds = options
        .remove("--timeout")
        .map_or(Ok(DEFAULT_TIMEOUT), |timeout| {
            timeout.parse().context("Invalid --timeout in seconds")
        })?;
    Ok(Request::CompareSftpFolders {
        reference,
        current,
        output_file: path::absolute(output_file)?,
        sha256_paths,
        timeout_seconds,
    })
}

fn source(options: &mut BTreeMap<String, String>, side: &str) -> Result<SftpFolderSelection> {
    let pane_flag = format!("--{side}-pane");
    let root_flag = format!("--{side}-root");
    let pane = options
        .remove(&pane_flag)
        .with_context(|| format!("Provide {pane_flag}"))?
        .parse()
        .with_context(|| format!("{pane_flag} requires a positive pane ID"))?;
    let path = options
        .remove(&root_flag)
        .with_context(|| format!("Provide {root_flag}"))?;
    let generation_flag = format!("--{side}-connection-generation");
    let connection_generation = options
        .remove(&generation_flag)
        .map(|generation| {
            generation
                .parse()
                .with_context(|| format!("{generation_flag} requires a positive generation"))
        })
        .transpose()?;
    Ok(SftpFolderSelection {
        pane,
        path,
        connection_generation,
    })
}
