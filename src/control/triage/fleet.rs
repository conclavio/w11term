use super::{LinuxTriageTarget, TransferCancel, TriageReport, diagnostic_destination};
use crate::{
    diagnostic_text::safe_text,
    local_files::publish_new_directory,
    ssh::triage::{
        BATCH_SUMMARY_NAME, TriageBatch, TriageBatchOutcome, TriageBatchStatus, TriageBatchTarget,
        batch_report_name,
    },
};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::{
    fs::File,
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Debug, Serialize)]
pub struct LinuxTriageBatchReceipt {
    pub path: PathBuf,
    pub summary_path: PathBuf,
    pub outcome: TriageBatchOutcome,
    pub targets: Vec<TriageBatchTarget>,
}

pub(super) struct Capture {
    pub target: LinuxTriageTarget,
    pub endpoint: String,
    pub result: Result<TriageReport>,
}

pub(super) fn publish(
    output_directory: &Path,
    captures: Vec<Capture>,
    cancel: &TransferCancel,
) -> Result<LinuxTriageBatchReceipt> {
    let parent = diagnostic_destination(output_directory, "Linux triage batch")?;
    output_directory
        .to_str()
        .context("The Linux triage output path cannot be encoded as JSON")?;
    ensure!(
        !captures.is_empty(),
        "Choose at least one Linux triage target"
    );
    check_cancel(cancel)?;
    let stage = tempfile::Builder::new()
        .prefix(".w11term-linux-triage-")
        .tempdir_in(parent)
        .context("Staging the Linux triage batch")?;

    let mut targets = Vec::with_capacity(captures.len());
    for (index, capture) in captures.into_iter().enumerate() {
        check_cancel(cancel)?;
        let status = match capture.result {
            Ok(report) => {
                let name = batch_report_name(index);
                report
                    .save(&stage.path().join(&name))
                    .with_context(|| format!("Staging the triage report {name}"))?;
                TriageBatchStatus::Collected { report: name }
            }
            Err(error) => TriageBatchStatus::Failed {
                error: format!("{error:#}"),
            },
        };
        targets.push(TriageBatchTarget {
            pane: capture.target.pane,
            connection_generation: capture.target.connection_generation,
            endpoint: safe_text(&capture.endpoint),
            status,
        });
    }
    let summary = TriageBatch::new(output_directory.join(BATCH_SUMMARY_NAME), targets)?;
    {
        let mut output = File::create(stage.path().join(BATCH_SUMMARY_NAME))
            .context("Creating the Linux triage batch summary")?;
        serde_json::to_writer_pretty(&mut output, &summary)?;
        writeln!(output)?;
        output.sync_all()?;
    }
    let receipt = LinuxTriageBatchReceipt {
        path: output_directory.to_owned(),
        summary_path: summary.path().to_owned(),
        outcome: summary.outcome(),
        targets: summary.into_targets(),
    };
    check_cancel(cancel)?;
    publish_new_directory(stage.path(), output_directory, || cancel.is_cancelled())
        .with_context(|| format!("Publishing Linux triage in {}", output_directory.display()))?;
    // Publication consumed the staging path. Do not delete anything created there later.
    let _ = stage.keep();
    Ok(receipt)
}

fn check_cancel(cancel: &TransferCancel) -> Result<()> {
    ensure!(
        !cancel.is_cancelled(),
        "The Linux triage batch was canceled"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::validate_linux_triage_endpoints;
    use serde_json::{Value, json};
    use std::{fs, num::NonZeroU64};

    fn capture(pane: u64, result: Result<TriageReport>) -> Capture {
        Capture {
            target: LinuxTriageTarget {
                pane: NonZeroU64::new(pane).unwrap(),
                connection_generation: NonZeroU64::new(23).unwrap(),
            },
            endpoint: format!("ops@host-{pane}.example:22"),
            result,
        }
    }

    fn report(pane: u64) -> Result<TriageReport> {
        let probes = [
            "uptime", "dmesg", "vmstat", "mpstat", "pidstat", "iostat", "free", "sar-dev",
            "sar-tcp", "top",
        ];
        let output = json!({ "text": "", "at_byte_limit": false });
        Ok(serde_json::from_value(json!({
            "version": 1,
            "target": {
                "connection_generation": 23,
                "host": format!("host-{pane}.example"),
                "user": "ops",
                "port": 22,
                "host_key_fingerprint": "SHA256:fixture",
                "deadline_seconds": 60,
                "max_bytes_per_stream": 16384,
                "probes": probes.map(|id| json!({ "id": id, "command": id, "sampling": "" })),
            },
            "collection": {
                "started_unix_ms": 1,
                "finished_unix_ms": 2,
                "supervisor_status": 0,
                "samples": probes.map(|id| json!({ "id": id, "status": "ok", "stdout": output, "stderr": output })),
            },
        }))?)
    }

    #[test]
    fn publication_keeps_target_order_and_report_ordinals_past_a_failure() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let output = directory.path().join("batch");
        let error = anyhow::anyhow!("tool refused\u{001b} {}", "x".repeat(1024));
        let receipt = publish(
            &output,
            vec![
                capture(31, report(31)),
                capture(8, Err(error)),
                capture(19, report(19)),
            ],
            &TransferCancel::default(),
        )?;
        let summary_path = output.join(BATCH_SUMMARY_NAME);
        let manifest: Value = serde_json::from_slice(&fs::read(&summary_path)?)?;
        assert_eq!(manifest["kind"], "w11term-linux-triage-batch");
        assert_eq!(manifest["schema_version"], 1);
        assert_eq!(manifest["outcome"], "partial");
        assert_eq!(receipt.outcome, TriageBatchOutcome::Partial);
        assert_eq!(receipt.targets[0].pane.get(), 31);
        assert_eq!(
            serde_json::to_value(receipt)?,
            json!({
                "path": output, "summary_path": summary_path,
                "outcome": "partial", "targets": manifest["targets"],
            })
        );
        let targets = manifest["targets"].as_array().unwrap();
        assert_eq!(targets.len(), 3);
        assert_eq!(targets[0]["pane"], 31);
        assert_eq!(targets[0]["connection_generation"], 23);
        assert_eq!(targets[0]["endpoint"], "ops@host-31.example:22");
        assert_eq!(targets[0]["status"], "collected");
        assert_eq!(targets[0]["report"], "host-01.json");
        assert_eq!(targets[1]["pane"], 8);
        assert_eq!(targets[1]["status"], "failed");
        assert!(targets[1].get("report").is_none());
        let error = targets[1]["error"].as_str().unwrap();
        assert!(error.starts_with("tool refused\\u{1b}"));
        assert_eq!(error.chars().count(), 512);
        assert_eq!(targets[2]["pane"], 19);
        assert_eq!(targets[2]["report"], "host-03.json");
        assert!(!output.join("host-02.json").exists());
        assert_eq!(
            TriageReport::load(&output.join("host-01.json"))?
                .target
                .host,
            "host-31.example"
        );
        let loaded = TriageBatch::load(&summary_path)?;
        assert_eq!(loaded.outcome(), TriageBatchOutcome::Partial);
        assert_eq!(loaded.targets()[0].pane.get(), 31);
        assert!(loaded.load_report(1).is_err());
        let (report, path) = loaded.load_report(2)?;
        assert_eq!(report.target.host, "host-19.example");
        assert_eq!(path, output.join("host-03.json"));
        fs::copy(&path, output.join("host-01.json"))?;
        assert!(loaded.load_report(0).is_err());
        let mut replaced: Value = serde_json::from_slice(&fs::read(&path)?)?;
        replaced["target"]["connection_generation"] = json!(24);
        fs::write(&path, serde_json::to_vec(&replaced)?)?;
        assert!(loaded.load_report(2).is_err());
        Ok(())
    }

    #[test]
    fn publication_does_not_replace_existing_files_or_directories() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let folder = directory.path().join("existing");
        let file = directory.path().join("existing.json");
        fs::create_dir(&folder)?;
        fs::write(folder.join("sentinel"), b"original folder")?;
        fs::write(&file, b"original file")?;
        for destination in [&folder, &file] {
            assert!(
                publish(
                    destination,
                    vec![capture(9, report(9)), capture(12, report(12))],
                    &TransferCancel::default()
                )
                .is_err()
            );
        }
        assert_eq!(fs::read(folder.join("sentinel"))?, b"original folder");
        assert_eq!(fs::read(file)?, b"original file");
        assert!(!folder.join(BATCH_SUMMARY_NAME).exists());
        Ok(())
    }

    #[test]
    fn failed_batch_saves_only_its_summary() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let output = directory.path().join("batch");
        let receipt = publish(
            &output,
            vec![
                capture(9, Err(anyhow::anyhow!("Exec refused"))),
                capture(12, Err(anyhow::anyhow!("Connection closed"))),
            ],
            &TransferCancel::default(),
        )?;
        let manifest: Value = serde_json::from_slice(&fs::read(output.join(BATCH_SUMMARY_NAME))?)?;
        assert_eq!(receipt.outcome, TriageBatchOutcome::Failed);
        let receipt = serde_json::to_value(receipt)?;
        assert_eq!(receipt["outcome"], "failed");
        assert_eq!(manifest["outcome"], "failed");
        assert_eq!(manifest["targets"], receipt["targets"]);
        assert_eq!(manifest["targets"][0]["error"], "Exec refused");
        assert_eq!(manifest["targets"][1]["error"], "Connection closed");
        assert_eq!(fs::read_dir(output)?.count(), 1);
        Ok(())
    }

    #[test]
    fn endpoint_preflight_treats_host_case_as_insignificant() -> Result<()> {
        let first = report(9)?.target;
        let mut same = report(9)?.target;
        same.host.make_ascii_uppercase();
        assert!(validate_linux_triage_endpoints([&first, &same]).is_err());
        same.user.make_ascii_uppercase();
        assert!(validate_linux_triage_endpoints([&first, &same]).is_ok());
        Ok(())
    }

    #[test]
    fn cancellation_leaves_no_published_or_staged_batch() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let cancel = TransferCancel::default();
        cancel.cancel();
        let result = publish(
            &directory.path().join("batch"),
            vec![capture(9, report(9)), capture(12, report(12))],
            &cancel,
        );
        assert!(result.is_err());
        assert!(fs::read_dir(directory.path())?.next().is_none());
        Ok(())
    }
}
