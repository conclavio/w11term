use anyhow::{Context, Result, bail, ensure};
use std::{collections::BTreeMap, path};
use w11term::{
    control::{Request, SftpFolderReference, SftpFolderSelection},
    sftp::DEFAULT_TIMEOUT,
};

pub(super) const VERB: &str = "compare-sftp-folders";
pub(super) const SAVE_VERB: &str = "save-sftp-folder-reference";
pub(super) const HELP: &str = concat!(
    "w11term-cli [--pid PID] save-sftp-folder-reference --pane ID --root REMOTE --output-file PATH ",
    "[--connection-generation N] [--verify-sha256 RELATIVE]... [--timeout SECONDS]\n",
    "w11term-cli [--pid PID] compare-sftp-folders ",
    "(--reference-pane ID --reference-root REMOTE [--reference-connection-generation N] | --reference-file PATH) ",
    "--current-pane ID --current-root REMOTE --output-file PATH ",
    "[--current-connection-generation N] ",
    "[--verify-sha256 RELATIVE]... [--timeout SECONDS]"
);

pub(super) fn parse(verb: &str, args: impl Iterator<Item = String>) -> Result<Request> {
    let mut args = args.peekable();
    let mut options = BTreeMap::new();
    let mut sha256_paths = Vec::new();
    while let Some(flag) = args.next() {
        let value = args
            .next_if(|value| !value.is_empty())
            .with_context(|| format!("{flag} requires a value"))?;
        match flag.as_str() {
            "--verify-sha256" => sha256_paths.push(value),
            "--pane"
            | "--root"
            | "--connection-generation"
            | "--reference-pane"
            | "--reference-root"
            | "--reference-file"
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
            _ => bail!("Unknown option {flag} for {verb}"),
        }
    }
    let output_file = options
        .remove("--output-file")
        .context("Provide --output-file")?;
    let timeout_seconds = options
        .remove("--timeout")
        .map_or(Ok(DEFAULT_TIMEOUT), |timeout| {
            timeout.parse().context("Invalid --timeout in seconds")
        })?;
    let output_file = path::absolute(output_file)?;
    let request = if verb == SAVE_VERB {
        Request::SaveSftpFolderReference {
            source: source(&mut options, "")?,
            output_file,
            sha256_paths,
            timeout_seconds,
        }
    } else {
        let reference = match options.remove("--reference-file") {
            Some(file) => SftpFolderReference::Saved {
                file: path::absolute(file)?,
            },
            None => SftpFolderReference::Live(source(&mut options, "reference-")?),
        };
        Request::CompareSftpFolders {
            reference,
            current: source(&mut options, "current-")?,
            output_file,
            sha256_paths,
            timeout_seconds,
        }
    };
    if let Some((flag, _)) = options.first_key_value() {
        bail!("{flag} does not apply to this {verb} invocation");
    }
    Ok(request)
}

fn source(options: &mut BTreeMap<String, String>, prefix: &str) -> Result<SftpFolderSelection> {
    let pane_flag = format!("--{prefix}pane");
    let root_flag = format!("--{prefix}root");
    let pane = options
        .remove(&pane_flag)
        .with_context(|| format!("Provide {pane_flag}"))?
        .parse()
        .with_context(|| format!("{pane_flag} requires a positive pane ID"))?;
    let path = options
        .remove(&root_flag)
        .with_context(|| format!("Provide {root_flag}"))?;
    let generation_flag = format!("--{prefix}connection-generation");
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
