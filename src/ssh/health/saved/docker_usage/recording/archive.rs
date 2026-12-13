use super::{
    Budget, MAX_RECORDING_BYTES, Outcome, Recording, RecordingComparisonOptions, Sort,
    read_bounded, validate_recording_budgets,
};
use crate::ssh::health::saved::docker_usage::archive::{Snapshot, source_name, valid_source};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    borrow::Borrow,
    io::{self, Write},
    path::{Path, PathBuf},
};

pub(in crate::ssh::health::saved) const ARCHIVE_KIND: &str =
    "w11term-docker-usage-recording-comparison-archive";
pub(in crate::ssh::health::saved) const MAX_ARCHIVE_BYTES: u64 =
    2 * MAX_RECORDING_BYTES + 64 * 1024;
const TOO_LARGE: &str = "Docker recording comparison archive exceeds its maximum size";
const VERSION: u8 = 1;

#[derive(Deserialize, Serialize)]
pub struct Archive<R = Recording> {
    kind: String,
    schema_version: u8,
    view: View,
    before: Snapshot<R>,
    after: Snapshot<R>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    gate: Option<RecordingArchiveGate>,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RecordingArchiveGate {
    pub budgets: Vec<Budget>,
    pub outcome: Outcome,
}

#[derive(Default, Deserialize, Serialize)]
pub struct View {
    pub query: String,
    pub sort: Sort,
    pub match_replacements_by_name: bool,
}

impl Archive {
    pub fn open(path: &Path) -> Result<Self> {
        let bytes = read_bounded(path, MAX_ARCHIVE_BYTES, TOO_LARGE)?;
        let archive: Self = serde_json::from_slice(&bytes)
            .context("Invalid Docker recording comparison archive")?;
        ensure!(
            archive.kind == ARCHIVE_KIND,
            "Choose a Docker recording comparison archive"
        );
        ensure!(
            archive.schema_version == VERSION,
            "Unsupported Docker recording comparison archive version {}",
            archive.schema_version
        );
        for side in [&archive.before, &archive.after] {
            ensure!(
                valid_source(&side.name),
                "Invalid source name in Docker recording comparison archive"
            );
            side.report.validate()?;
        }
        archive
            .before
            .report
            .ensure_same_endpoint(&archive.after.report)?;
        if let Some(gate) = archive.gate() {
            validate_recording_budgets(&gate.budgets)?;
            ensure!(
                archive.gate_outcome(&gate.budgets)? == gate.outcome,
                "Stored Docker gate outcome does not match the recordings and comparison view"
            );
        }
        Ok(archive)
    }

    pub fn into_parts(self) -> ([PathBuf; 2], [Recording; 2], View) {
        let Self {
            before,
            after,
            view,
            ..
        } = self;
        (
            [before.name.into(), after.name.into()],
            [before.report, after.report],
            view,
        )
    }
}

impl<R> Archive<R> {
    pub fn gate(&self) -> Option<&RecordingArchiveGate> {
        self.gate.as_ref()
    }
}

impl<R: Serialize> Archive<R> {
    pub fn write(&self, mut out: impl Write) -> io::Result<()> {
        let bytes = serde_json::to_vec(self).map_err(io::Error::other)?;
        if bytes.len() as u64 >= MAX_ARCHIVE_BYTES {
            return Err(io::Error::new(io::ErrorKind::InvalidData, TOO_LARGE));
        }
        out.write_all(&bytes)?;
        writeln!(out)
    }
}

impl<R: Borrow<Recording>> Archive<R> {
    fn gate_outcome(&self, budgets: &[Budget]) -> Result<Outcome> {
        let comparison = self.before.report.borrow().compare_peaks(
            self.after.report.borrow(),
            [Path::new(&self.before.name), Path::new(&self.after.name)],
            RecordingComparisonOptions {
                filter: &self.view.query,
                sort: self.view.sort,
                match_replacements_by_name: self.view.match_replacements_by_name,
            },
        )?;
        Ok(comparison.check_increases(budgets)?.outcome)
    }
}

impl Recording {
    pub fn write_comparison_archive(
        &self,
        after: &Self,
        paths: [&Path; 2],
        options: RecordingComparisonOptions<'_>,
        out: impl Write,
    ) -> io::Result<()> {
        self.comparison_archive(after, paths, options)
            .map_err(io::Error::other)?
            .write(out)
    }

    pub fn checked_comparison_archive<'a>(
        &'a self,
        after: &'a Self,
        paths: [&Path; 2],
        options: RecordingComparisonOptions<'_>,
        budgets: &[Budget],
    ) -> Result<Archive<&'a Recording>> {
        validate_recording_budgets(budgets)?;
        let mut archive = self.comparison_archive(after, paths, options)?;
        let outcome = archive.gate_outcome(budgets)?;
        archive.gate = Some(RecordingArchiveGate {
            budgets: budgets.to_vec(),
            outcome,
        });
        Ok(archive)
    }

    fn comparison_archive<'a>(
        &'a self,
        after: &'a Self,
        [before_path, after_path]: [&Path; 2],
        options: RecordingComparisonOptions<'_>,
    ) -> Result<Archive<&'a Recording>> {
        self.validate()?;
        after.validate()?;
        self.ensure_same_endpoint(after)?;
        Ok(Archive {
            kind: ARCHIVE_KIND.into(),
            schema_version: VERSION,
            view: View {
                query: options.filter.into(),
                sort: options.sort,
                match_replacements_by_name: options.match_replacements_by_name,
            },
            before: Snapshot {
                name: source_name(before_path)?,
                report: self,
            },
            after: Snapshot {
                name: source_name(after_path)?,
                report: after,
            },
            gate: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::health::saved::docker_usage::{Endpoint, Reading, Row, Scope};
    use chrono::{DateTime, TimeDelta};
    use serde_json::{Value, json};
    use std::fs;

    const CPU: Budget = Budget {
        metric: Sort::Cpu,
        maximum: 3000,
    };

    fn recording(id: char, value: u64) -> Result<Recording> {
        let then = DateTime::parse_from_rfc3339("2026-06-30T23:55:00.125-07:00")?;
        let mut recording = Recording::new(
            Endpoint {
                host: "docker.example".into(),
                user: "ops".into(),
                port: 22,
            },
            Scope::default(),
            Sort::Cpu,
            then,
            5,
        );
        let row = |digit: char, name: &str, cpu| Row {
            id: digit.to_string().repeat(64),
            name: name.into(),
            usage: Some(Reading {
                cpu_basis_points: Some(cpu),
                memory_used_bytes: Some(128),
                memory_limit_basis_points: Some(50),
                memory_display: String::new(),
                network_display: String::new(),
                block_io_display: String::new(),
                tasks: Some(1),
            }),
        };
        recording.push_capture(then, vec![row(id, "web", 500), row('f', "stable", 1000)]);
        recording.push_capture(
            then + TimeDelta::seconds(5),
            vec![row(id, "web", value), row('f', "stable", 1000)],
        );
        Ok(recording)
    }

    fn view() -> RecordingComparisonOptions<'static> {
        RecordingComparisonOptions {
            filter: "web",
            sort: Sort::Cpu,
            match_replacements_by_name: true,
        }
    }

    #[test]
    fn checked_archives_preserve_the_budgets_and_legacy_archives_stay_unchecked() -> Result<()> {
        let before = recording('a', 1000)?;
        let after = recording('b', 4000)?;
        let paths = [Path::new("before.json"), Path::new("after.json")];
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("paired.json");

        let archive = before.checked_comparison_archive(&after, paths, view(), &[CPU])?;
        assert_eq!(archive.gate().unwrap().outcome, Outcome::Passed);
        archive.write(fs::File::create(&path)?)?;
        let opened = Archive::open(&path)?;
        let expected = RecordingArchiveGate {
            budgets: vec![CPU],
            outcome: Outcome::Passed,
        };
        assert_eq!(opened.gate(), Some(&expected));
        let (names, [baseline, observed], settings) = opened.into_parts();
        assert_eq!(names, paths.map(Path::to_owned));
        assert_eq!(settings.query, "web");
        assert!(settings.match_replacements_by_name);
        assert_eq!(baseline.duration_seconds(), 5);
        assert_eq!(observed.duration_seconds(), 5);

        before.write_comparison_archive(&after, paths, view(), fs::File::create(&path)?)?;
        let legacy: Value = serde_json::from_slice(&fs::read(&path)?)?;
        assert!(legacy.get("gate").is_none());
        assert!(Archive::open(&path)?.gate().is_none());
        Ok(())
    }

    #[test]
    fn checked_archive_rejects_inconsistent_verdict_view_and_budget_shapes() -> Result<()> {
        let before = recording('a', 1000)?;
        let after = recording('b', 4001)?;
        let paths = [Path::new("before.json"), Path::new("after.json")];
        let archive = before.checked_comparison_archive(&after, paths, view(), &[CPU])?;
        assert_eq!(archive.gate().unwrap().outcome, Outcome::Exceeded);
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("paired.json");
        archive.write(fs::File::create(&path)?)?;
        assert_eq!(Archive::open(&path)?.gate(), archive.gate());

        let valid: Value = serde_json::from_slice(&fs::read(&path)?)?;
        let rejects = |document: &Value| -> Result<()> {
            fs::write(&path, serde_json::to_vec(document)?)?;
            assert!(Archive::open(&path).is_err());
            Ok(())
        };
        let mut changed = valid.clone();
        changed["gate"]["outcome"] = json!(Outcome::Passed);
        rejects(&changed)?;
        let mut changed = valid.clone();
        changed["view"]["query"] = json!("stable");
        rejects(&changed)?;
        let mut changed = valid.clone();
        changed["view"]["match_replacements_by_name"] = json!(false);
        rejects(&changed)?;
        let mut changed = valid.clone();
        changed["gate"]["budgets"] = json!([CPU, CPU]);
        rejects(&changed)?;
        let mut changed = valid;
        changed["gate"]["budgets"][0]["unexpected"] = json!(true);
        rejects(&changed)?;
        Ok(())
    }

    #[test]
    fn validates_one_to_three_distinct_recording_budgets() {
        let memory = Budget {
            metric: Sort::Memory,
            maximum: 0,
        };
        let memory_limit = Budget {
            metric: Sort::MemoryLimit,
            maximum: 10,
        };
        assert!(validate_recording_budgets(&[CPU]).is_ok());
        assert!(validate_recording_budgets(&[CPU, memory, memory_limit]).is_ok());
        assert!(validate_recording_budgets(&[]).is_err());
        assert!(validate_recording_budgets(&[CPU, CPU]).is_err());
        assert!(validate_recording_budgets(&[CPU, memory, memory_limit, CPU]).is_err());
    }
}
