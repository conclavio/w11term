use super::offline::write_report;
use anyhow::{Context, Result};
use std::{io::Write, path, process::ExitCode};
use w11term::sftp::{FolderComparisonReport, folder_check::evaluate};

#[path = "sftp_folder_check/policy.rs"]
mod policy;
use policy::Options;

pub(super) const VERB: &str = "check-sftp-folder-comparison";
pub(super) const SAVE_POLICY_VERB: &str = "save-sftp-folder-check-policy";
pub(super) const HELP: &str = concat!(
    "w11term-cli check-sftp-folder-comparison REPORT [--policy PATH | CRITERIA] [--output-file PATH]\n",
    "Criteria options are --max-changed-paths N, --path-prefix RELATIVE, --exclude-path-prefix RELATIVE, ",
    "--require-matching-sha256 RELATIVE, --reference-root PATH, --current-root PATH, ",
    "--reference-destination LABEL, and --current-destination LABEL.\n",
    "When no criteria are supplied, deployment evidence uses its recorded policy.",
);
pub(super) const SAVE_POLICY_HELP: &str = "w11term-cli save-sftp-folder-check-policy --output-file PATH [CRITERIA]\nUse the criteria options from check-sftp-folder-comparison --help.";

pub(super) fn save_policy(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let options = Options::parse(args)?;
    let output_file = options.output_file.context("Provide --output-file")?;
    options.validate_for_save()?;
    write_report(stdout, Some(output_file), |output| options.save(output))
}

pub(super) fn check(args: &[String], stdout: &mut dyn Write) -> Result<ExitCode> {
    let (report, args) = args.split_first().context(HELP)?;
    let options = Options::parse(args)?;
    let output_file = options.output_file;
    let report = FolderComparisonReport::open(&path::absolute(report)?)?;
    let criteria = options.check_criteria(
        report
            .deployment_policy
            .as_ref()
            .map(|policy| &policy.criteria),
    )?;
    let result = evaluate(&report, &criteria);
    write_report(stdout, output_file, |output| {
        serde_json::to_writer_pretty(&mut *output, &result)?;
        writeln!(output)
    })?;
    Ok(result.status.exit_code())
}
