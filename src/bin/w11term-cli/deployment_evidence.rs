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
            self, BatchArchive, EarlierEvidence,
            compare::{Comparison, EarlierRun, GateStatus, RegressionGate},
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

#[derive(Debug, Default)]
pub(super) struct BatchOptions {
    pub bundle: Option<PathBuf>,
    pub compare_with: Option<EarlierEvidence>,
    pub require_no_regressions: bool,
}

impl BatchOptions {
    pub(super) fn stage(self, request: &mut Request) -> Result<Option<BatchEvidence>> {
        if self.bundle.is_none() && self.compare_with.is_none() {
            return Ok(None);
        }
        let (Request::CheckSftpDeployments {
            report_directory, ..
        }
        | Request::CheckSshGroupDeployments {
            report_directory, ..
        }) = request
        else {
            bail!("Only a deployment batch can capture evidence");
        };
        let cancel = TransferCancel::default();
        let earlier = self
            .compare_with
            .map(|input| EarlierRun::open(&input, &cancel))
            .transpose()?;
        let archive = BatchArchive::new(self.bundle, report_directory.clone())?;
        *report_directory = Some(archive.directory().to_owned());
        Ok(Some(BatchEvidence {
            archive,
            earlier,
            cancel,
        }))
    }
}

pub(super) struct BatchEvidence {
    archive: BatchArchive,
    earlier: Option<EarlierRun>,
    cancel: TransferCancel,
}

impl BatchEvidence {
    pub(super) fn finish(self, reply: &mut Reply) {
        let Some(result) = reply.result.as_mut() else {
            return;
        };
        let packed = self
            .archive
            .publish(result, &self.cancel)
            .map_err(|error| self.archive.redact_staging_path(&format!("{error:#}")));
        let Some(result) = result.as_object_mut() else {
            return;
        };
        if self.archive.private_reports()
            && let Some(targets) = result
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
                    *error = self.archive.redact_staging_path(value).into();
                }
            }
        }
        if let Some(path) = self.archive.published_path() {
            match &packed {
                Ok(()) => result.insert("evidence_bundle".into(), serde_json::json!(path)),
                Err(error) => result.insert("evidence_bundle_error".into(), error.clone().into()),
            };
        }
        if let Some(earlier) = self.earlier {
            let comparison = packed.and_then(|()| {
                let opened = self
                    .archive
                    .compare(earlier, &self.cancel)
                    .map_err(|error| format!("{error:#}"))?;
                let comparison = &opened.comparison;
                serde_json::to_value(ComparisonOutput {
                    comparison,
                    regression_gate: Some(comparison.regression_gate),
                })
                .map_err(|error| error.to_string())
            });
            match comparison {
                Ok(comparison) => result.insert("comparison".into(), comparison),
                Err(error) => result.insert("comparison_error".into(), error.into()),
            };
        }
    }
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
    Ok(regression_gate.map_or(ExitCode::SUCCESS, |gate| gate_exit_code(gate.status)))
}

pub(super) fn gate_exit_code(status: GateStatus) -> ExitCode {
    match status {
        GateStatus::Regressed => ExitCode::from(2),
        GateStatus::Inconclusive => ExitCode::FAILURE,
        GateStatus::Passed => ExitCode::SUCCESS,
    }
}
