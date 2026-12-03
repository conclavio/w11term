use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::BTreeMap,
    num::NonZeroU64,
    path::{self, PathBuf},
};
use w11term::{
    control::{Request, SftpFolderReference, SftpFolderSelection, SftpRosterSelection},
    sftp::DEFAULT_TIMEOUT,
};

pub(super) const VERB: &str = "compare-sftp-folders";
pub(super) const SAVE_VERB: &str = "save-sftp-folder-reference";
pub(super) const CHECK_VERB: &str = "check-sftp-deployment";
pub(super) const BATCH_VERB: &str = "check-sftp-deployments";
pub(super) const HELP: &str = concat!(
    "w11term-cli [--pid PID] save-sftp-folder-reference --pane ID --root REMOTE --output-file PATH ",
    "[--connection-generation N] [--verify-sha256 RELATIVE]... [--timeout SECONDS]\n",
    "w11term-cli [--pid PID] compare-sftp-folders ",
    "(--reference-pane ID --reference-root REMOTE [--reference-connection-generation N] | --reference-file PATH) ",
    "--current-pane ID --current-root REMOTE --output-file PATH ",
    "[--current-connection-generation N] ",
    "[--verify-sha256 RELATIVE]... [--timeout SECONDS]\n",
    "w11term-cli [--pid PID] check-sftp-deployment --reference-file PATH --policy PATH ",
    "--current-pane ID --current-root REMOTE ",
    "[--current-connection-generation N] [--report-file PATH] [--timeout SECONDS]\n",
    "w11term-cli [--pid PID] check-sftp-deployments --reference-file PATH --policy PATH ",
    "--current-root REMOTE (--current-pane ID[:GENERATION]... | --window ID --tab ID) ",
    "[--report-directory PATH] [--timeout SECONDS]"
);

pub(super) fn parse(verb: &str, args: impl Iterator<Item = String>) -> Result<Request> {
    let mut args = args.peekable();
    let mut options = BTreeMap::new();
    let mut sha256_paths = Vec::new();
    let mut batch_panes = Vec::new();
    while let Some(flag) = args.next() {
        let value = args
            .next_if(|value| !value.is_empty())
            .with_context(|| format!("{flag} requires a value"))?;
        match flag.as_str() {
            "--verify-sha256" => sha256_paths.push(value),
            "--current-pane" if verb == BATCH_VERB => batch_panes.push(batch_pane(&value)?),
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
            | "--policy"
            | "--report-file"
            | "--report-directory"
            | "--window"
            | "--tab"
            | "--output-file" => {
                ensure!(
                    options.insert(flag.clone(), value).is_none(),
                    "Specify {flag} only once"
                );
            }
            _ => bail!("Unknown option {flag} for {verb}"),
        }
    }
    let timeout_seconds = options
        .remove("--timeout")
        .map_or(Ok(DEFAULT_TIMEOUT), |timeout| {
            timeout.parse().context("Invalid --timeout in seconds")
        })?;
    let request = match verb {
        SAVE_VERB => Request::SaveSftpFolderReference {
            source: source(&mut options, "")?,
            output_file: required_path(&mut options, "--output-file")?,
            sha256_paths,
            timeout_seconds,
        },
        VERB => {
            let reference = match options.remove("--reference-file") {
                Some(file) => SftpFolderReference::Saved {
                    file: path::absolute(file)?,
                },
                None => SftpFolderReference::Live(source(&mut options, "reference-")?),
            };
            Request::CompareSftpFolders {
                reference,
                current: source(&mut options, "current-")?,
                output_file: required_path(&mut options, "--output-file")?,
                sha256_paths,
                timeout_seconds,
            }
        }
        CHECK_VERB => {
            ensure!(
                sha256_paths.is_empty(),
                "The policy selects files to verify for {CHECK_VERB}"
            );
            Request::CheckSftpDeployment {
                reference_file: required_path(&mut options, "--reference-file")?,
                policy_file: required_path(&mut options, "--policy")?,
                current: source(&mut options, "current-")?,
                report_file: options
                    .remove("--report-file")
                    .map(path::absolute)
                    .transpose()?,
                timeout_seconds,
            }
        }
        BATCH_VERB => {
            ensure!(
                sha256_paths.is_empty(),
                "The policy selects files to verify for {BATCH_VERB}"
            );
            let root = options
                .remove("--current-root")
                .context("Provide --current-root")?;
            let reference_file = required_path(&mut options, "--reference-file")?;
            let policy_file = required_path(&mut options, "--policy")?;
            let report_directory = options
                .remove("--report-directory")
                .map(path::absolute)
                .transpose()?;
            match (options.remove("--window"), options.remove("--tab")) {
                (Some(window), Some(tab)) => {
                    ensure!(
                        batch_panes.is_empty(),
                        "Use --current-pane or a checked roster, not both"
                    );
                    let roster = SftpRosterSelection {
                        window_id: window
                            .parse()
                            .context("--window needs a positive window ID")?,
                        tab_id: tab.parse().context("--tab needs a positive group tab ID")?,
                        path: root,
                    };
                    Request::CheckSshGroupDeployments {
                        reference_file,
                        policy_file,
                        roster,
                        report_directory,
                        timeout_seconds,
                    }
                }
                (None, None) => {
                    ensure!(
                        !batch_panes.is_empty(),
                        "Provide --current-pane or both --window and --tab"
                    );
                    let targets = batch_panes
                        .into_iter()
                        .map(|(pane, connection_generation)| SftpFolderSelection {
                            pane,
                            path: root.clone(),
                            connection_generation,
                        })
                        .collect();
                    Request::CheckSftpDeployments {
                        reference_file,
                        policy_file,
                        targets,
                        report_directory,
                        timeout_seconds,
                    }
                }
                _ => bail!("Provide both --window and --tab to check a roster"),
            }
        }
        _ => bail!("Unknown SFTP folder command {verb}"),
    };
    if let Some((flag, _)) = options.first_key_value() {
        bail!("{flag} does not apply to this {verb} invocation");
    }
    Ok(request)
}

fn batch_pane(value: &str) -> Result<(NonZeroU64, Option<NonZeroU64>)> {
    let (pane, generation) = value
        .split_once(':')
        .map_or((value, None), |(pane, generation)| (pane, Some(generation)));
    let pane = pane
        .parse()
        .context("--current-pane needs a positive pane ID")?;
    let generation = generation
        .map(|value| {
            value
                .parse()
                .context("--current-pane needs a positive connection generation")
        })
        .transpose()?;
    Ok((pane, generation))
}

fn required_path(options: &mut BTreeMap<String, String>, flag: &str) -> Result<PathBuf> {
    let value = options
        .remove(flag)
        .with_context(|| format!("Provide {flag}"))?;
    Ok(path::absolute(value)?)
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
