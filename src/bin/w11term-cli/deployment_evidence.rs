use anyhow::{Context, Result, bail, ensure};
use std::{
    io::Write,
    num::NonZeroU64,
    path::{self, PathBuf},
    process::ExitCode,
};
use w11term::{
    control::{Reply, Request},
    sftp::{
        TransferCancel,
        deployment_evidence::{
            self,
            compare::{Comparison, GateStatus, RegressionGate},
        },
    },
};

pub(super) const SUMMARY_VERB: &str = "summarize-sftp-deployment-evidence";
pub(super) const SUMMARY_HELP: &str = "w11term-cli summarize-sftp-deployment-evidence ZIP";
pub(super) const EXTRACT_VERB: &str = "extract-sftp-deployment-report";
pub(super) const EXTRACT_HELP: &str =
    "w11term-cli extract-sftp-deployment-report ZIP --pane ID --output-file PATH";
pub(super) const COMPARE_VERB: &str = "compare-sftp-deployment-evidence";
pub(super) const COMPARE_HELP: &str = concat!(
    "w11term-cli compare-sftp-deployment-evidence BEFORE_ZIP AFTER_ZIP ",
    "[--changes-only] [--require-no-regressions] [--format json|text] [--output-file PATH]"
);

pub(super) fn stage(
    destination: PathBuf,
    request: &mut Request,
) -> Result<deployment_evidence::Export> {
    let (Request::CheckSftpDeployments {
        report_directory, ..
    }
    | Request::CheckSshGroupDeployments {
        report_directory, ..
    }) = request
    else {
        bail!("Only a deployment batch can save an evidence bundle");
    };
    ensure!(
        report_directory.is_none(),
        "Choose --report-directory or --evidence-bundle"
    );
    let export = deployment_evidence::Export::new(destination)?;
    *report_directory = Some(export.directory().to_owned());
    Ok(export)
}

pub(super) fn finish(export: deployment_evidence::Export, reply: &mut Reply) {
    let Some(result) = reply.result.as_mut() else {
        return;
    };
    let packed = export.publish(result, &TransferCancel::default());
    let Some(result) = result.as_object_mut() else {
        return;
    };
    if let Some(targets) = result
        .get_mut("targets")
        .and_then(serde_json::Value::as_array_mut)
    {
        for row in targets
            .iter_mut()
            .filter_map(serde_json::Value::as_object_mut)
        {
            row.remove("report_path");
            if let Some(error) = row.get_mut("error")
                && let Some(value) = error.as_str()
            {
                *error = export.redact_staging_path(value).into();
            }
        }
    }
    match packed {
        Ok(()) => result.insert(
            "evidence_bundle".into(),
            serde_json::json!(export.destination()),
        ),
        Err(error) => result.insert(
            "evidence_bundle_error".into(),
            serde_json::json!(export.redact_staging_path(&format!("{error:#}"))),
        ),
    };
}

pub(super) fn summarize(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let [archive] = args else {
        bail!("{SUMMARY_HELP}")
    };
    let evidence = deployment_evidence::summarize(&path::absolute(archive)?)?;
    serde_json::to_writer_pretty(&mut *stdout, &evidence)?;
    writeln!(stdout)?;
    Ok(())
}

pub(super) fn extract(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let [archive, pane_flag, pane, output_flag, destination] = args else {
        bail!("{EXTRACT_HELP}")
    };
    ensure!(
        pane_flag == "--pane" && output_flag == "--output-file",
        "{EXTRACT_HELP}"
    );
    let pane: NonZeroU64 = pane.parse().context("--pane needs a positive pane ID")?;
    let destination = path::absolute(destination)?;
    deployment_evidence::extract_report(&path::absolute(archive)?, pane, &destination)?;
    super::offline::write_reply(
        stdout,
        serde_json::json!({ "file": destination, "pane": pane }),
    )
}

#[derive(serde::Serialize)]
struct ComparisonOutput<'a> {
    #[serde(flatten)]
    comparison: &'a Comparison,
    #[serde(skip_serializing_if = "Option::is_none")]
    regression_gate: Option<RegressionGate>,
}

pub(super) fn compare(args: &[String], stdout: &mut dyn Write) -> Result<ExitCode> {
    let [before, after, flags @ ..] = args else {
        bail!("{COMPARE_HELP}");
    };
    let mut flags = flags.iter();
    let mut output = None;
    let mut text = None;
    let mut changes_only = false;
    let mut require_no_regressions = false;
    while let Some(flag) = flags.next() {
        match flag.as_str() {
            "--changes-only" => {
                ensure!(!changes_only, "Specify --changes-only only once");
                changes_only = true;
            }
            "--require-no-regressions" => {
                ensure!(
                    !require_no_regressions,
                    "Specify --require-no-regressions only once"
                );
                require_no_regressions = true;
            }
            "--format" => {
                ensure!(text.is_none(), "Specify --format only once");
                text = Some(match flags.next().map(String::as_str) {
                    Some("json") => false,
                    Some("text") => true,
                    _ => bail!("--format requires json or text"),
                });
            }
            "--output-file" => {
                ensure!(output.is_none(), "Specify --output-file only once");
                output = Some(
                    flags
                        .next()
                        .filter(|path| !path.is_empty())
                        .context("--output-file requires a path")?
                        .as_str(),
                );
            }
            _ => bail!("Unknown option {flag} for {COMPARE_VERB}"),
        }
    }
    let comparison = Comparison::open(
        &path::absolute(before)?,
        &path::absolute(after)?,
        changes_only,
    )?;
    let regression_gate = require_no_regressions.then_some(comparison.regression_gate);
    super::offline::write_report(stdout, output, |output| {
        if text.unwrap_or(false) {
            if let Some(gate) = regression_gate {
                writeln!(output, "{gate}")?;
            }
            comparison.write_text(output)
        } else {
            let report = ComparisonOutput {
                comparison: &comparison,
                regression_gate,
            };
            serde_json::to_writer_pretty(&mut *output, &report)?;
            writeln!(output)
        }
    })?;
    Ok(match regression_gate.map(|gate| gate.status) {
        Some(GateStatus::Regressed) => ExitCode::from(2),
        Some(GateStatus::Inconclusive) => ExitCode::FAILURE,
        Some(GateStatus::Passed) | None => ExitCode::SUCCESS,
    })
}
