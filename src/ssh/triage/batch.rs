use super::Report;
use crate::diagnostic_text::{safe_text, ssh_endpoint};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs::File,
    io::Read,
    num::NonZeroU64,
    path::{Path, PathBuf},
};
use windows::Win32::Storage::FileSystem::{FILE_SHARE_DELETE, FILE_SHARE_READ};

pub(crate) const BATCH_SUMMARY_NAME: &str = "summary.json";
const KIND: &str = "w11term-linux-triage-batch";
const VERSION: u8 = 1;
// Leave room for JSON escaping of four full endpoint labels and their errors.
const MAX_SUMMARY_BYTES: u64 = 256 * 1024;
const MAX_ENDPOINT_BYTES: usize = 16 * 1024;
const MAX_ERROR_CHARS: usize = 512;

#[derive(Serialize)]
#[serde(transparent)]
pub struct TriageBatch {
    summary: Summary,
    #[serde(skip)]
    path: PathBuf,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Summary {
    kind: String,
    schema_version: u8,
    outcome: TriageBatchOutcome,
    targets: Vec<TriageBatchTarget>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TriageBatchOutcome {
    Complete,
    Partial,
    Failed,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(from = "TargetWire")]
pub struct TriageBatchTarget {
    pub pane: NonZeroU64,
    pub connection_generation: NonZeroU64,
    pub endpoint: String,
    #[serde(flatten)]
    pub status: TriageBatchStatus,
}

#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "lowercase")]
pub enum TriageBatchStatus {
    Collected { report: String },
    Failed { error: String },
}

#[derive(Deserialize)]
#[serde(tag = "status", rename_all = "lowercase", deny_unknown_fields)]
enum TargetWire {
    Collected {
        pane: NonZeroU64,
        connection_generation: NonZeroU64,
        endpoint: String,
        report: String,
    },
    Failed {
        pane: NonZeroU64,
        connection_generation: NonZeroU64,
        endpoint: String,
        error: String,
    },
}

impl From<TargetWire> for TriageBatchTarget {
    fn from(target: TargetWire) -> Self {
        let (pane, connection_generation, endpoint, status) = match target {
            TargetWire::Collected {
                pane,
                connection_generation,
                endpoint,
                report,
            } => (
                pane,
                connection_generation,
                endpoint,
                TriageBatchStatus::Collected { report },
            ),
            TargetWire::Failed {
                pane,
                connection_generation,
                endpoint,
                error,
            } => (
                pane,
                connection_generation,
                endpoint,
                TriageBatchStatus::Failed { error },
            ),
        };
        Self {
            pane,
            connection_generation,
            endpoint,
            status,
        }
    }
}

impl TriageBatch {
    pub(crate) fn new(path: PathBuf, targets: Vec<TriageBatchTarget>) -> Result<Self> {
        let mut batch = Self {
            summary: Summary {
                kind: KIND.into(),
                schema_version: VERSION,
                outcome: outcome(&targets),
                targets,
            },
            path,
        };
        batch.summary.validate()?;
        Ok(batch)
    }

    /// Identify a batch by its wire marker before validating its contents.
    pub fn has_format(path: &Path) -> bool {
        #[derive(Deserialize)]
        struct Marker {
            kind: String,
        }
        read_summary(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Marker>(without_bom(&bytes)).ok())
            .is_some_and(|marker| marker.kind == KIND)
    }

    pub fn load(path: &Path) -> Result<Self> {
        let path = std::path::absolute(path)?;
        let bytes = read_summary(&path)?;
        let mut summary: Summary = serde_json::from_slice(without_bom(&bytes))
            .context("Reading the Linux triage batch summary")?;
        summary.validate()?;
        Ok(Self { summary, path })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn targets(&self) -> &[TriageBatchTarget] {
        &self.summary.targets
    }

    pub(crate) fn into_targets(self) -> Vec<TriageBatchTarget> {
        self.summary.targets
    }

    pub fn outcome(&self) -> TriageBatchOutcome {
        self.summary.outcome
    }

    /// Open the report for a zero-based row index in the saved order.
    pub fn load_report(&self, index: usize) -> Result<(Report, PathBuf)> {
        let target = self
            .targets()
            .get(index)
            .context("The Linux triage batch has no such target")?;
        if !matches!(target.status, TriageBatchStatus::Collected { .. }) {
            bail!("The Linux triage target has no collected report");
        }
        let parent = self
            .path
            .parent()
            .context("The Linux triage batch has no parent folder")?;
        let path = parent.join(batch_report_name(index));
        let input = crate::local_files::open_read_only(&path, FILE_SHARE_READ | FILE_SHARE_DELETE)
            .context("Opening a local Linux triage report beside its summary")?
            .context("The Linux triage report is missing from its batch folder")?;
        let report = Report::read(input).context("Reading the collected Linux triage report")?;
        let plan = &report.target;
        ensure!(
            plan.connection_generation == target.connection_generation.get()
                && safe_text(&ssh_endpoint(&plan.user, &plan.host, plan.port)) == target.endpoint,
            "The collected report does not match the Linux triage batch target"
        );
        Ok((report, path))
    }
}

impl Summary {
    fn validate(&mut self) -> Result<()> {
        ensure!(
            self.kind == KIND && self.schema_version == VERSION,
            "Unsupported Linux triage batch format"
        );
        ensure!(
            (2..=4).contains(&self.targets.len()),
            "A Linux triage batch requires two to four targets"
        );
        ensure!(
            self.outcome == outcome(&self.targets),
            "The Linux triage batch outcome does not match its targets"
        );
        let mut panes = BTreeSet::new();
        for (index, target) in self.targets.iter_mut().enumerate() {
            ensure!(
                panes.insert(target.pane),
                "The Linux triage batch repeats a pane"
            );
            ensure!(
                !target.endpoint.trim().is_empty()
                    && target.endpoint.len() <= MAX_ENDPOINT_BYTES
                    && safe_text(&target.endpoint) == target.endpoint,
                "Invalid Linux triage batch target endpoint"
            );
            match &mut target.status {
                TriageBatchStatus::Collected { report } => {
                    ensure!(
                        *report == batch_report_name(index),
                        "Invalid Linux triage batch report name"
                    );
                }
                TriageBatchStatus::Failed { error } => {
                    ensure!(
                        !error.trim().is_empty(),
                        "A failed Linux triage target needs an error"
                    );
                    let excerpt: String = error.chars().take(MAX_ERROR_CHARS).collect();
                    *error = safe_text(&excerpt).chars().take(MAX_ERROR_CHARS).collect();
                }
            }
        }
        Ok(())
    }
}

fn outcome(targets: &[TriageBatchTarget]) -> TriageBatchOutcome {
    let collected = targets
        .iter()
        .filter(|target| matches!(target.status, TriageBatchStatus::Collected { .. }))
        .count();
    match collected {
        0 => TriageBatchOutcome::Failed,
        count if count == targets.len() => TriageBatchOutcome::Complete,
        _ => TriageBatchOutcome::Partial,
    }
}

pub(crate) fn batch_report_name(index: usize) -> String {
    format!("host-{:02}.json", index + 1)
}

fn read_summary(path: &Path) -> Result<Vec<u8>> {
    let metadata = path
        .metadata()
        .context("Reading Linux triage batch file information")?;
    ensure!(
        metadata.is_file(),
        "Choose a regular Linux triage batch summary file"
    );
    ensure!(
        metadata.len() <= MAX_SUMMARY_BYTES,
        "The Linux triage batch summary exceeds its size limit"
    );
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_SUMMARY_BYTES + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_SUMMARY_BYTES,
        "The Linux triage batch summary exceeds its size limit"
    );
    Ok(bytes)
}

fn without_bom(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::fs;

    fn partial() -> Value {
        json!({
            "kind": KIND, "schema_version": VERSION, "outcome": "partial",
            "targets": [
                {
                    "pane": 8, "connection_generation": 21, "endpoint": "admin@first.example:22",
                    "status": "collected", "report": "host-01.json"
                },
                {
                    "pane": 2, "connection_generation": 5, "endpoint": "admin@last.example:22",
                    "status": "failed", "error": "Tool-only channel refused"
                }
            ],
        })
    }

    #[test]
    fn recognizes_the_marker_and_rejects_invalid_batch_content() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join(BATCH_SUMMARY_NAME);
        let valid = partial();
        fs::write(&path, serde_json::to_vec(&valid)?)?;
        assert!(TriageBatch::has_format(&path));
        assert_eq!(TriageBatch::load(&path)?.targets()[1].pane.get(), 2);

        let rejects = |summary: &Value| -> Result<()> {
            fs::write(&path, serde_json::to_vec(summary)?)?;
            assert!(TriageBatch::has_format(&path));
            assert!(TriageBatch::load(&path).is_err());
            Ok(())
        };
        for name in [
            "../host-01.json",
            "host-02.json",
            r"C:\temp\host-01.json",
            "host-01.json:stream",
        ] {
            let mut changed = valid.clone();
            changed["targets"][0]["report"] = json!(name);
            rejects(&changed)?;
        }
        let mut changed = valid.clone();
        changed["targets"][1]["report"] = json!("host-02.json");
        rejects(&changed)?;
        let mut changed = valid.clone();
        changed["targets"][1]["pane"] = json!(8);
        rejects(&changed)?;
        let mut changed = valid.clone();
        changed["targets"].as_array_mut().unwrap().pop();
        rejects(&changed)?;
        let mut changed = valid.clone();
        changed["outcome"] = json!("complete");
        rejects(&changed)?;
        let mut changed = valid;
        changed["schema_version"] = json!(2);
        rejects(&changed)?;

        fs::write(&path, vec![b' '; MAX_SUMMARY_BYTES as usize + 1])?;
        assert!(!TriageBatch::has_format(&path));
        assert!(TriageBatch::load(&path).is_err());
        assert!(!TriageBatch::has_format(
            &directory.path().join("missing.json")
        ));
        Ok(())
    }

    #[test]
    fn a_batch_report_requires_a_regular_local_sibling() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let summary = directory.path().join(BATCH_SUMMARY_NAME);
        fs::write(&summary, serde_json::to_vec(&partial())?)?;
        let batch = TriageBatch::load(&summary)?;
        assert!(
            matches!(batch.load_report(0), Err(error) if error.to_string().contains("missing"))
        );

        fs::create_dir(directory.path().join("host-01.json"))?;
        assert!(
            matches!(batch.load_report(0), Err(error) if format!("{error:#}").contains("Unexpected local path type"))
        );
        assert_eq!(batch.targets()[0].pane.get(), 8);
        Ok(())
    }
}
