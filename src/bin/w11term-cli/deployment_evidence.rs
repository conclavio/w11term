use anyhow::{Context, Result, bail, ensure};
use std::{
    io::Write,
    num::NonZeroU64,
    path::{self, PathBuf},
};
use w11term::{
    control::{Reply, Request},
    sftp::deployment_evidence,
};

pub(super) const SUMMARY_VERB: &str = "summarize-sftp-deployment-evidence";
pub(super) const SUMMARY_HELP: &str = "w11term-cli summarize-sftp-deployment-evidence ZIP";
pub(super) const EXTRACT_VERB: &str = "extract-sftp-deployment-report";
pub(super) const EXTRACT_HELP: &str =
    "w11term-cli extract-sftp-deployment-report ZIP --pane ID --output-file PATH";

pub(super) struct Export {
    directory: tempfile::TempDir,
    destination: PathBuf,
}

impl Export {
    pub(super) fn stage(destination: PathBuf, request: &mut Request) -> Result<Self> {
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
        ensure!(
            !destination.try_exists()?,
            "The deployment evidence ZIP already exists"
        );
        ensure!(
            destination.parent().is_some_and(|parent| parent.is_dir()),
            "Choose an existing parent folder for the deployment evidence ZIP"
        );
        let directory = tempfile::Builder::new()
            .prefix("w11term-deployment-evidence-")
            .tempdir()
            .context("Creating temporary deployment evidence storage")?;
        *report_directory = Some(directory.path().to_owned());
        Ok(Self {
            directory,
            destination,
        })
    }

    pub(super) fn finish(self, reply: &mut Reply) {
        let Some(result) = reply.result.as_mut() else {
            return;
        };
        let packed = deployment_evidence::pack(result, self.directory.path(), &self.destination);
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
                    *error = value
                        .replace(
                            self.directory.path().to_string_lossy().as_ref(),
                            "temporary deployment evidence",
                        )
                        .into();
                }
            }
        }
        match packed {
            Ok(()) => result.insert(
                "evidence_bundle".into(),
                serde_json::json!(self.destination),
            ),
            Err(error) => result.insert(
                "evidence_bundle_error".into(),
                serde_json::json!(format!("{error:#}")),
            ),
        };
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
