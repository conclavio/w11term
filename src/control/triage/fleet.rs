use super::{LinuxTriageTarget, TransferCancel, TriageReport, diagnostic_destination};
use crate::{diagnostic_text::safe_text, local_files::publish_new_directory};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::{Value, json};
use std::{fs::File, io::Write, num::NonZeroU64, path::Path};

const SUMMARY: &str = "summary.json";
const MAX_ERROR_CHARS: usize = 512;

pub(super) struct Capture {
    pub target: LinuxTriageTarget,
    pub endpoint: String,
    pub result: Result<TriageReport>,
}

#[derive(Serialize)]
struct TargetSummary {
    pane: NonZeroU64,
    connection_generation: NonZeroU64,
    endpoint: String,
    #[serde(flatten)]
    status: Status,
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "lowercase")]
enum Status {
    Collected { report: String },
    Failed { error: String },
}

pub(super) fn publish(
    output_directory: &Path,
    captures: Vec<Capture>,
    cancel: &TransferCancel,
) -> Result<Value> {
    let parent = diagnostic_destination(output_directory, "Linux triage batch")?;
    ensure!(
        !captures.is_empty(),
        "Choose at least one Linux triage target"
    );
    check_cancel(cancel)?;
    let stage = tempfile::Builder::new()
        .prefix(".w11term-linux-triage-")
        .tempdir_in(parent)
        .context("Staging the Linux triage batch")?;

    let mut collected = 0;
    let mut targets = Vec::with_capacity(captures.len());
    for (index, capture) in captures.into_iter().enumerate() {
        check_cancel(cancel)?;
        let status = match capture.result {
            Ok(report) => {
                let name = format!("host-{:02}.json", index + 1);
                report
                    .save(&stage.path().join(&name))
                    .with_context(|| format!("Staging the triage report {name}"))?;
                collected += 1;
                Status::Collected { report: name }
            }
            Err(error) => Status::Failed {
                error: bounded_error(&error),
            },
        };
        targets.push(TargetSummary {
            pane: capture.target.pane,
            connection_generation: capture.target.connection_generation,
            endpoint: safe_text(&capture.endpoint),
            status,
        });
    }
    let outcome = match collected {
        0 => "failed",
        count if count == targets.len() => "complete",
        _ => "partial",
    };
    let summary = json!({
        "kind": "w11term-linux-triage-batch",
        "schema_version": 1,
        "outcome": outcome,
        "targets": &targets,
    });
    {
        let mut output = File::create(stage.path().join(SUMMARY))
            .context("Creating the Linux triage batch summary")?;
        serde_json::to_writer_pretty(&mut output, &summary)?;
        writeln!(output)?;
        output.sync_all()?;
    }
    let receipt = json!({
        "path": serde_json::to_value(output_directory)?,
        "summary_path": serde_json::to_value(output_directory.join(SUMMARY))?,
        "outcome": outcome,
        "targets": targets,
    });
    check_cancel(cancel)?;
    publish_new_directory(stage.path(), output_directory)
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

fn bounded_error(error: &anyhow::Error) -> String {
    let displayed: String = format!("{error:#}").chars().take(MAX_ERROR_CHARS).collect();
    safe_text(&displayed)
        .chars()
        .take(MAX_ERROR_CHARS)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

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
        let manifest: Value = serde_json::from_slice(&fs::read(output.join(SUMMARY))?)?;
        assert_eq!(manifest["kind"], "w11term-linux-triage-batch");
        assert_eq!(manifest["schema_version"], 1);
        assert_eq!(manifest["outcome"], "partial");
        assert_eq!(receipt["outcome"], manifest["outcome"]);
        assert_eq!(receipt["path"], json!(output));
        assert_eq!(receipt["summary_path"], json!(output.join(SUMMARY)));
        assert_eq!(receipt["targets"], manifest["targets"]);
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
        assert_eq!(error.chars().count(), MAX_ERROR_CHARS);
        assert_eq!(targets[2]["pane"], 19);
        assert_eq!(targets[2]["report"], "host-03.json");
        assert!(!output.join("host-02.json").exists());
        assert_eq!(
            TriageReport::load(&output.join("host-01.json"))?
                .target
                .host,
            "host-31.example"
        );
        assert_eq!(
            TriageReport::load(&output.join("host-03.json"))?
                .target
                .host,
            "host-19.example"
        );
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
                    vec![capture(9, report(9))],
                    &TransferCancel::default()
                )
                .is_err()
            );
        }
        assert_eq!(fs::read(folder.join("sentinel"))?, b"original folder");
        assert_eq!(fs::read(file)?, b"original file");
        assert!(!folder.join(SUMMARY).exists());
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
        let manifest: Value = serde_json::from_slice(&fs::read(output.join(SUMMARY))?)?;
        assert_eq!(receipt["outcome"], "failed");
        assert_eq!(manifest["outcome"], "failed");
        assert_eq!(manifest["targets"], receipt["targets"]);
        assert_eq!(manifest["targets"][0]["error"], "Exec refused");
        assert_eq!(manifest["targets"][1]["error"], "Connection closed");
        assert_eq!(fs::read_dir(output)?.count(), 1);
        Ok(())
    }

    #[test]
    fn cancellation_leaves_no_published_or_staged_batch() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let cancel = TransferCancel::default();
        cancel.cancel();
        let result = publish(
            &directory.path().join("batch"),
            vec![capture(9, report(9))],
            &cancel,
        );
        assert!(result.is_err());
        assert!(fs::read_dir(directory.path())?.next().is_none());
        Ok(())
    }
}
