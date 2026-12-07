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
        DeploymentInput, TransferCancel,
        deployment_evidence::{
            self, BatchArchive, EarlierEvidence,
            compare::{
                Comparison, EarlierRun, GateStatus, OpenedComparison, RegressionGate, Side, archive,
            },
        },
    },
};

pub(super) const SUMMARY_VERB: &str = "summarize-sftp-deployment-evidence";
pub(super) const SUMMARY_HELP: &str = "w11term-cli summarize-sftp-deployment-evidence ZIP";
pub(super) const EXTRACT_VERB: &str = "extract-sftp-deployment-report";
pub(super) const EXTRACT_HELP: &str =
    "w11term-cli extract-sftp-deployment-report ZIP --pane ID --output-file PATH";
pub(super) const EXTRACT_RUN_VERB: &str = "extract-sftp-deployment-run";
pub(super) const EXTRACT_RUN_HELP: &str =
    "w11term-cli extract-sftp-deployment-run BUNDLE --side before|after --output-file ZIP";
pub(super) const COMPARE_VERB: &str = "compare-sftp-deployment-evidence";
pub(super) const COMPARE_HELP: &str = concat!(
    "w11term-cli compare-sftp-deployment-evidence (BEFORE_ZIP AFTER_ZIP | --archive BUNDLE) ",
    "[--changes-only] [--require-no-regressions] [--format json|text|archive] [--output-file PATH]"
);

#[derive(Debug, Default)]
pub(super) struct BatchOptions {
    pub bundle: Option<PathBuf>,
    pub compare_with: Option<DeploymentInput<EarlierEvidence>>,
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
            .map(|input| EarlierRun::open_input(&input, &cancel))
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

pub(super) fn extract_run(args: &[String], stdout: &mut dyn Write) -> Result<()> {
    let [bundle, side_flag, side_name, output_flag, destination] = args else {
        bail!("{EXTRACT_RUN_HELP}")
    };
    ensure!(
        side_flag == "--side" && output_flag == "--output-file",
        "{EXTRACT_RUN_HELP}"
    );
    let side = match side_name.as_str() {
        "before" => Side::Before,
        "after" => Side::After,
        _ => bail!("Choose --side before or after"),
    };
    let destination = path::absolute(destination)?;
    let cancel = TransferCancel::default();
    let (comparison, _) = archive::open(&path::absolute(bundle)?, &cancel)?;
    archive::save_run(&comparison, side, &destination, &cancel)?;
    super::offline::write_reply(
        stdout,
        serde_json::json!({ "file": destination, "side": side_name }),
    )
}

#[derive(serde::Serialize)]
struct ComparisonOutput<'a> {
    #[serde(flatten)]
    comparison: &'a Comparison,
    #[serde(skip_serializing_if = "Option::is_none")]
    regression_gate: Option<RegressionGate>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Format {
    Json,
    Text,
    Archive,
}

pub(super) fn compare(args: &[String], stdout: &mut dyn Write) -> Result<ExitCode> {
    let [source, second, flags @ ..] = args else {
        bail!("{COMPARE_HELP}");
    };
    let mut flags = flags.iter();
    let mut output = None;
    let mut format = None;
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
                ensure!(format.is_none(), "Specify --format only once");
                format = Some(match flags.next().map(String::as_str) {
                    Some("json") => Format::Json,
                    Some("text") => Format::Text,
                    Some("archive") => Format::Archive,
                    _ => bail!("--format requires json, text, or archive"),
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
    let format = format.unwrap_or(Format::Json);
    let archive_destination = if format == Format::Archive {
        ensure!(
            !changes_only,
            "--changes-only applies to JSON and text output"
        );
        Some(path::absolute(
            output.context("--format archive requires --output-file PATH")?,
        )?)
    } else {
        None
    };
    let cancel = TransferCancel::default();
    let (mut opened, labels) = if source == "--archive" {
        archive::open(&path::absolute(second)?, &cancel)?
    } else {
        let paths = [path::absolute(source)?, path::absolute(second)?];
        let labels = paths.each_ref().map(|path| {
            path.file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy()
                .into_owned()
        });
        (
            OpenedComparison::open(&paths[0], &paths[1], &cancel)?,
            labels,
        )
    };
    let regression_gate = require_no_regressions.then_some(opened.comparison.regression_gate);
    let exit = regression_gate.map_or(ExitCode::SUCCESS, |gate| gate_exit_code(gate.status));
    if let Some(destination) = archive_destination {
        archive::save(
            &opened,
            labels.each_ref().map(String::as_str),
            &destination,
            &cancel,
        )?;
        super::offline::write_reply(stdout, serde_json::json!({"path": destination}))?;
        return Ok(exit);
    }
    let comparison = &mut opened.comparison;
    if changes_only {
        comparison.retain_changes();
    }
    super::offline::write_report(stdout, output, |output| {
        if format == Format::Text {
            if let Some(gate) = regression_gate {
                writeln!(output, "{gate}")?;
            }
            comparison.write_text(output)
        } else {
            let report = ComparisonOutput {
                comparison,
                regression_gate,
            };
            serde_json::to_writer_pretty(&mut *output, &report)?;
            writeln!(output)
        }
    })?;
    Ok(exit)
}

pub(super) fn gate_exit_code(status: GateStatus) -> ExitCode {
    match status {
        GateStatus::Regressed => ExitCode::from(2),
        GateStatus::Inconclusive => ExitCode::FAILURE,
        GateStatus::Passed => ExitCode::SUCCESS,
    }
}
