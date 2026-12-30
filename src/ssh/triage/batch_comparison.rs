use super::{Report, TriageBatch, TriageBatchStatus, TriageBatchTarget};
use crate::ssh::Endpoint;
use anyhow::{Context, Result, ensure};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Arc,
};

mod budget;
mod export;
pub use budget::{
    TriageFleetBudgetIssue, TriageFleetBudgetLimit, TriageFleetBudgetReport, TriageFleetBudgetRow,
};

pub struct TriageBatchComparison {
    batches: [Arc<TriageBatch>; 2],
    rows: Vec<TriageBatchComparisonRow>,
}

pub struct TriageBatchComparisonRow {
    endpoint: String,
    indices: [Option<usize>; 2],
}

impl TriageBatchComparisonRow {
    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }
}

impl TriageBatchComparison {
    pub fn new(before: Arc<TriageBatch>, after: Arc<TriageBatch>) -> Result<Self> {
        let before_endpoints = endpoints(&before, "Before")?;
        let after_endpoints = endpoints(&after, "After")?;
        let mut unmatched_after: BTreeMap<_, _> = after_endpoints
            .iter()
            .enumerate()
            .map(|(index, endpoint)| (endpoint, index))
            .collect();
        let mut rows: Vec<_> = before_endpoints
            .iter()
            .enumerate()
            .map(|(index, endpoint)| TriageBatchComparisonRow {
                endpoint: before.targets()[index].endpoint.clone(),
                indices: [Some(index), unmatched_after.remove(endpoint)],
            })
            .collect();
        rows.extend(
            after_endpoints
                .iter()
                .enumerate()
                .filter(|(_, endpoint)| unmatched_after.contains_key(*endpoint))
                .map(|(index, _)| TriageBatchComparisonRow {
                    endpoint: after.targets()[index].endpoint.clone(),
                    indices: [None, Some(index)],
                }),
        );
        Ok(Self {
            batches: [before, after],
            rows,
        })
    }

    pub fn before(&self) -> &Arc<TriageBatch> {
        &self.batches[0]
    }

    /// Paths of the Before and After batch summaries in their original order.
    pub fn paths(&self) -> [&Path; 2] {
        self.batches.each_ref().map(|batch| batch.path())
    }

    pub fn rows(&self) -> &[TriageBatchComparisonRow] {
        &self.rows
    }

    /// Find a row by the same canonical endpoint used to pair the batches.
    pub fn find_row(&self, endpoint: &str) -> Result<usize> {
        let key = Endpoint::from_display(endpoint)
            .context("Invalid SSH endpoint. Use user@host:port.")?;
        self.rows
            .iter()
            .position(|row| Endpoint::from_display(row.endpoint()).as_ref() == Some(&key))
            .context("SSH endpoint was not found in either Linux triage batch")
    }

    /// Return the saved target for row `index` on side 0 (Before) or 1 (After).
    pub fn side(&self, index: usize, side: usize) -> Option<&TriageBatchTarget> {
        let batch = self.batches.get(side)?;
        let target = self.rows.get(index)?.indices[side]?;
        batch.targets().get(target)
    }

    /// Whether both summaries declare a collected report for this row.
    pub fn has_report_pair(&self, index: usize) -> bool {
        (0..2).all(|side| {
            self.side(index, side)
                .is_some_and(|target| matches!(target.status, TriageBatchStatus::Collected { .. }))
        })
    }

    /// Open both reports for a row after checking each against its own summary.
    pub fn load_reports(&self, index: usize) -> Result<([Report; 2], [PathBuf; 2])> {
        let [before, after] = self
            .rows
            .get(index)
            .context("The comparison has no such Linux triage row")?
            .indices;
        let before = before.context("This SSH endpoint was absent from the Before batch")?;
        let after = after.context("This SSH endpoint was absent from the After batch")?;
        let (before, before_path) = self.batches[0]
            .load_report(before)
            .context("Opening the Before Linux triage report")?;
        let (after, after_path) = self.batches[1]
            .load_report(after)
            .context("Opening the After Linux triage report")?;
        ensure!(
            before.target.same_endpoint(&after.target),
            "The Before and After Linux triage reports have different SSH endpoints or host keys"
        );
        Ok(([before, after], [before_path, after_path]))
    }
}

fn endpoints(batch: &TriageBatch, side: &str) -> Result<Vec<Endpoint>> {
    let endpoints = batch
        .targets()
        .iter()
        .enumerate()
        .map(|(index, row)| {
            Endpoint::from_display(&row.endpoint).with_context(|| {
                format!(
                    "Invalid SSH endpoint on {side} Linux triage row {}",
                    index + 1
                )
            })
        })
        .collect::<Result<Vec<_>>>()?;
    ensure!(
        endpoints.iter().collect::<BTreeSet<_>>().len() == endpoints.len(),
        "The {side} Linux triage batch repeats an SSH endpoint"
    );
    Ok(endpoints)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::triage::{
        BATCH_SUMMARY_NAME, Collection, DEADLINE, Output, PROBES, Plan, Probe, STREAM_BYTES,
        Sample, SampleStatus, batch_report_name,
    };
    use crate::{
        ssh::health::saved::Outcome,
        triage_comparison::{Budget, BudgetMetric},
    };
    use serde_json::{Value, json};
    use std::{fs, num::NonZeroU64};

    fn saved_batch(
        parent: &Path,
        name: &str,
        rows: &[(u64, &str, Option<&str>)],
    ) -> Result<Arc<TriageBatch>> {
        let directory = parent.join(name);
        fs::create_dir(&directory)?;
        let path = directory.join(BATCH_SUMMARY_NAME);
        let targets = rows
            .iter()
            .enumerate()
            .map(|(index, &(pane, endpoint, error))| TriageBatchTarget {
                pane: NonZeroU64::new(pane).unwrap(),
                connection_generation: NonZeroU64::new(pane + 100).unwrap(),
                endpoint: endpoint.into(),
                status: error.map_or_else(
                    || TriageBatchStatus::Collected {
                        report: batch_report_name(index),
                    },
                    |error| TriageBatchStatus::Failed {
                        error: error.into(),
                    },
                ),
            })
            .collect();
        let batch = TriageBatch::new(path.clone(), targets)?;
        serde_json::to_writer(fs::File::create(&path)?, &batch)?;
        Ok(Arc::new(TriageBatch::load(&path)?))
    }

    #[test]
    fn pairs_normalized_endpoints_in_before_then_after_only_order() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        let before = saved_batch(
            root,
            "before",
            &[
                (3, "ops@ALPHA.example:22", None),
                (4, "ops@beta.example:22", Some("Collection refused")),
                (5, "ops@delta.example:22", None),
                (6, "ops@realm@[2001:0DB8:0::1]:2222", None),
            ],
        )?;
        let after = saved_batch(
            root,
            "after",
            &[
                (23, "ops@realm@[2001:db8::1]:2222", None),
                (24, "ops@alpha.example:22", None),
                (25, "Ops@alpha.example:22", None),
                (26, "ops@delta.example:2222", None),
            ],
        )?;
        let comparison = TriageBatchComparison::new(Arc::clone(&before), Arc::clone(&after))?;
        assert!(Arc::ptr_eq(comparison.before(), &before));
        assert_eq!(comparison.paths(), [before.path(), after.path()]);
        assert_eq!(
            comparison
                .rows()
                .iter()
                .map(TriageBatchComparisonRow::endpoint)
                .collect::<Vec<_>>(),
            [
                "ops@ALPHA.example:22",
                "ops@beta.example:22",
                "ops@delta.example:22",
                "ops@realm@[2001:0DB8:0::1]:2222",
                "Ops@alpha.example:22",
                "ops@delta.example:2222"
            ],
        );
        assert_eq!(comparison.side(0, 0).unwrap().pane.get(), 3);
        assert_eq!(comparison.side(0, 1).unwrap().pane.get(), 24);
        assert!(
            matches!(&comparison.side(1, 0).unwrap().status, TriageBatchStatus::Failed { error } if error == "Collection refused")
        );
        assert!(comparison.side(1, 1).is_none());
        assert!(comparison.side(2, 1).is_none());
        assert_eq!(comparison.side(3, 1).unwrap().pane.get(), 23);
        assert!(comparison.side(4, 0).is_none());
        assert!(comparison.side(5, 0).is_none());
        assert!(comparison.side(6, 0).is_none());
        assert!(comparison.side(0, 2).is_none());
        assert!(comparison.has_report_pair(0));
        assert!(!comparison.has_report_pair(1));
        assert!(comparison.load_reports(1).is_err());
        assert_eq!(comparison.find_row("ops@alpha.example:22")?, 0);
        assert_eq!(comparison.find_row("ops@realm@[2001:db8::1]:2222")?, 3);
        assert_eq!(comparison.find_row("Ops@alpha.example:22")?, 4);
        assert_eq!(comparison.find_row("ops@delta.example:2222")?, 5);
        assert!(
            comparison
                .find_row("ops@alpha.example:2200")
                .unwrap_err()
                .to_string()
                .contains("not found")
        );
        assert!(
            comparison
                .find_row("ops@alpha.example")
                .unwrap_err()
                .to_string()
                .contains("Invalid SSH endpoint")
        );
        Ok(())
    }

    #[test]
    fn exports_manifest_matrix_without_opening_per_host_reports() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        let before = saved_batch(
            root,
            "before",
            &[
                (3, "ops@ALPHA.example:22", None),
                (
                    4,
                    "ops@beta.example:22",
                    Some("Permission denied\t(no exec)\u{1b}"),
                ),
            ],
        )?;
        let after = saved_batch(
            root,
            "after",
            &[
                (23, "ops@delta.example:22", None),
                (24, "ops@alpha.example:22", None),
            ],
        )?;
        let comparison = TriageBatchComparison::new(before, after)?;
        let [before, after] = comparison.paths();
        assert!(before.is_absolute() && after.is_absolute());
        assert!(comparison.has_report_pair(0));
        assert!(comparison.load_reports(0).is_err());
        let mut json_bytes = Vec::new();
        comparison.write_json(&mut json_bytes)?;
        let exported: Value = serde_json::from_slice(&json_bytes)?;
        assert_eq!(
            exported,
            json!({
                "kind": "w11term-linux-triage-batch-comparison",
                "schema_version": 1,
                "before": { "path": before, "outcome": "partial" },
                "after": { "path": after, "outcome": "complete" },
                "rows": [
                    {
                        "endpoint": "ops@ALPHA.example:22", "has_report_pair": true,
                        "before": { "status": "collected", "pane": 3, "connection_generation": 103, "report": "host-01.json" },
                        "after": { "status": "collected", "pane": 24, "connection_generation": 124, "report": "host-02.json" },
                    },
                    {
                        "endpoint": "ops@beta.example:22", "has_report_pair": false,
                        "before": { "status": "failed", "pane": 4, "connection_generation": 104, "error": "Permission denied\t(no exec)\\u{1b}" },
                        "after": { "status": "absent" },
                    },
                    {
                        "endpoint": "ops@delta.example:22", "has_report_pair": false,
                        "before": { "status": "absent" },
                        "after": { "status": "collected", "pane": 23, "connection_generation": 123, "report": "host-01.json" },
                    },
                ],
            })
        );
        let mut text_bytes = Vec::new();
        comparison.write_text(&mut text_bytes)?;
        let text = String::from_utf8(text_bytes)?;
        assert!(text.contains(
            "ops@ALPHA.example:22\n  Before collected (pane 3, generation 103) · host-01.json"
        ));
        assert!(text.contains("ops@beta.example:22\n  Before failed (pane 4, generation 104) · Permission denied\\t(no exec)\\u{1b}\n  After absent"));
        assert!(text.contains("ops@delta.example:22\n  Before absent\n  After collected (pane 23, generation 123) · host-01.json"));
        assert!(!text.contains(['\t', '\u{1b}']));
        Ok(())
    }

    #[test]
    fn rejects_repeated_canonical_endpoints_on_either_side() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        let duplicate_hosts = saved_batch(
            root,
            "dns",
            &[
                (3, "ops@alpha.example:22", None),
                (4, "ops@ALPHA.example:22", None),
            ],
        )?;
        let duplicate_addresses = saved_batch(
            root,
            "ip",
            &[
                (3, "ops@[2001:0db8::1]:22", None),
                (4, "ops@[2001:db8:0::1]:22", None),
            ],
        )?;
        let valid = saved_batch(
            root,
            "valid",
            &[
                (3, "ops@alpha.example:22", None),
                (4, "ops@alpha.example:2200", None),
            ],
        )?;
        let error = TriageBatchComparison::new(duplicate_hosts, Arc::clone(&valid))
            .err()
            .context("Expected the duplicate Before endpoint to be refused")?;
        assert!(error.to_string().contains("Before"));
        let error = TriageBatchComparison::new(valid, duplicate_addresses)
            .err()
            .context("Expected the duplicate After endpoint to be refused")?;
        assert!(error.to_string().contains("After"));
        Ok(())
    }

    fn report(generation: u64, host: &str, fingerprint: &str) -> Report {
        Report {
            version: 1,
            target: Plan {
                connection_generation: generation,
                host: host.into(),
                user: "ops@realm".into(),
                port: 2222,
                host_key_fingerprint: fingerprint.into(),
                deadline_seconds: DEADLINE.as_secs(),
                max_bytes_per_stream: STREAM_BYTES,
                probes: PROBES.map(|(id, command, sampling)| Probe {
                    id: id.into(),
                    command: command.into(),
                    sampling: sampling.into(),
                    fallback_source: None,
                }),
            },
            collection: Collection {
                started_unix_ms: 1,
                finished_unix_ms: 2,
                supervisor_status: 0,
                stopped_by_user: false,
                samples: PROBES
                    .iter()
                    .map(|(id, _, _)| {
                        let output = || Output {
                            text: String::new(),
                            at_byte_limit: false,
                            base64: None,
                        };
                        Sample {
                            id: (*id).into(),
                            started_unix_ms: Some(1),
                            finished_unix_ms: Some(2),
                            exit_status: Some(0),
                            status: SampleStatus::Ok,
                            fallback_source: None,
                            stdout: output(),
                            stderr: output(),
                        }
                    })
                    .collect(),
            },
            findings: Vec::new(),
        }
    }

    #[test]
    fn fleet_budgets_keep_failed_rows_and_continue_to_verified_report_pairs() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        let before = saved_batch(
            root,
            "before",
            &[
                (1, "ops@realm@refused.example:2222", Some("exec refused")),
                (2, "ops@realm@stable.example:2222", None),
                (3, "ops@realm@busy.example:2222", None),
                (4, "ops@realm@unreadable.example:2222", None),
            ],
        )?;
        let after = saved_batch(
            root,
            "after",
            &[
                (5, "ops@realm@unreadable.example:2222", None),
                (6, "ops@realm@stable.example:2222", None),
                (7, "ops@realm@new.example:2222", Some("not connected")),
                (8, "ops@realm@busy.example:2222", None),
            ],
        )?;
        let save_cpu = |batch: &TriageBatch, index: usize, host, user_cpu| -> Result<()> {
            let generation = batch.targets()[index].connection_generation.get();
            let mut report = report(generation, host, "SHA256:same");
            let vmstat = report
                .collection
                .samples
                .iter_mut()
                .find(|sample| sample.id == "vmstat")
                .unwrap();
            vmstat.stdout.text = format!(
                "r b si so us sy id wa st\n99 1 42 42 95 4 1 0 0\n3 0 0 8 {user_cpu} 10 30 1 1\n"
            );
            // An unrelated incomplete probe must not disqualify the selected CPU budget.
            let dmesg = report
                .collection
                .samples
                .iter_mut()
                .find(|sample| sample.id == "dmesg")
                .unwrap();
            dmesg.status = SampleStatus::PermissionDenied;
            dmesg.exit_status = Some(1);
            report.save(
                &batch
                    .path()
                    .parent()
                    .unwrap()
                    .join(batch_report_name(index)),
            )
        };
        save_cpu(&before, 1, "stable.example", 30)?;
        save_cpu(&after, 1, "stable.example", 32)?;
        save_cpu(&before, 2, "busy.example", 20)?;
        save_cpu(&after, 3, "busy.example", 60)?;

        let comparison = TriageBatchComparison::new(before, after)?;
        let budget = |maximum_hundredths| Budget {
            metric: BudgetMetric::CpuBusy,
            maximum_hundredths,
            device: None,
            cpu: None,
            interface: None,
            process: None,
        };
        assert!(comparison.check_budgets(&[]).is_err());
        assert!(
            comparison
                .check_budgets(&[budget(500), budget(600)])
                .is_err()
        );
        let report = comparison.check_budgets(&[budget(500)])?;
        assert_eq!(report.outcome, Outcome::Exceeded);
        let mut bytes = Vec::new();
        report.write(&mut bytes)?;
        let json: Value = serde_json::from_slice(&bytes)?;
        assert_eq!(json["kind"], "w11term-linux-triage-batch-check");
        assert_eq!(json["schema_version"], 1);
        assert_eq!(json["before"]["outcome"], "partial");
        assert_eq!(json["after"]["outcome"], "partial");
        assert_eq!(
            json["counts"],
            json!({"passed": 1, "exceeded": 1, "inconclusive": 3})
        );
        let rows = json["rows"].as_array().unwrap();
        assert_eq!(rows[0]["before"]["error"], "exec refused");
        assert!(rows.iter().all(|row| row.get("fingerprint").is_none()));
        assert!(report.rows()[0].report_fingerprint().is_none());
        assert!(report.rows()[3].report_fingerprint().is_none());
        let stamp = report.rows()[2].report_fingerprint().unwrap();
        let (mut reports, _) = comparison.load_reports(2)?;
        let fingerprint = |reports: [Report; 2]| {
            crate::triage_comparison::Comparison::new(reports.map(Arc::new), [None, None])
                .report_fingerprint()
        };
        assert_eq!(stamp, fingerprint(comparison.load_reports(2)?.0)?);
        reports.swap(0, 1);
        assert_ne!(stamp, fingerprint(reports)?);
        let (mut reports, _) = comparison.load_reports(2)?;
        reports[0].collection.samples[0]
            .stdout
            .text
            .push_str("changed");
        assert_ne!(stamp, fingerprint(reports)?);
        assert_eq!(
            rows[0]["issues"],
            json!([
                {"code": "collection_failed", "side": "before", "reason": "exec refused"},
                {"code": "absent", "side": "after"},
            ])
        );
        assert!(rows[0].get("check").is_none());
        assert_eq!(rows[1]["check"]["kind"], "w11term-linux-triage-check");
        assert_eq!(rows[1]["check"]["outcome"], "passed");
        assert!(rows[1].get("issues").is_none());
        assert_eq!(rows[2]["check"]["outcome"], "exceeded");
        assert_eq!(rows[3]["before"]["status"], "collected");
        assert_eq!(rows[3]["after"]["status"], "collected");
        assert_eq!(rows[3]["issues"][0]["code"], "report_pair_unavailable");
        assert_eq!(rows[4]["endpoint"], "ops@realm@new.example:2222");
        assert_eq!(
            rows[4]["issues"][0],
            json!({"code": "absent", "side": "before"})
        );
        assert_eq!(
            comparison.check_budgets(&[budget(4000)])?.outcome,
            Outcome::Inconclusive
        );
        Ok(())
    }

    #[test]
    fn report_pairs_require_a_common_canonical_endpoint_and_host_key() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let root = directory.path();
        let before = saved_batch(
            root,
            "before",
            &[
                (3, "ops@realm@[2001:0DB8:0000::1]:2222", None),
                (4, "ops@other.example:22", Some("Collection refused")),
            ],
        )?;
        let after = saved_batch(
            root,
            "after",
            &[
                (6, "ops@other.example:22", None),
                (9, "ops@realm@[2001:db8::1]:2222", None),
            ],
        )?;
        let before_path = root.join("before").join("host-01.json");
        let after_path = root.join("after").join("host-02.json");
        report(103, "2001:0DB8:0000::1", "SHA256:same").save(&before_path)?;
        report(109, "2001:db8::1", "SHA256:same").save(&after_path)?;
        let comparison = TriageBatchComparison::new(before, after)?;
        assert!(comparison.has_report_pair(0));
        assert!(!comparison.has_report_pair(1));
        assert!(comparison.load_reports(1).is_err());
        let ([first, second], paths) = comparison.load_reports(0)?;
        assert_eq!(paths, [before_path, after_path.clone()]);
        assert_eq!(first.target.connection_generation, 103);
        assert_eq!(second.target.connection_generation, 109);
        assert_eq!(first.target.host, "2001:0DB8:0000::1");
        assert_eq!(second.target.host, "2001:db8::1");

        serde_json::to_writer(
            fs::File::create(after_path)?,
            &report(109, "2001:db8::1", "SHA256:rotated"),
        )?;
        let error = comparison
            .load_reports(0)
            .err()
            .context("Expected the changed host key to be refused")?;
        assert!(
            error
                .to_string()
                .contains("different SSH endpoints or host keys")
        );
        assert_eq!(comparison.rows().len(), 2);
        assert_eq!(comparison.side(0, 1).unwrap().pane.get(), 9);
        assert!(
            matches!(&comparison.side(1, 0).unwrap().status, TriageBatchStatus::Failed { error } if error == "Collection refused")
        );
        Ok(())
    }
}
