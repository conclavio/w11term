use super::{MAX_BYTES, Report, Selection, Sort, read_bounded};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    io::{self, Write},
    path::Path,
};

pub(in crate::ssh::health::saved) const ARCHIVE_KIND: &str = "w11term-docker-usage-comparison";
const VERSION: u8 = 1;
const MAX_SOURCE_BYTES: usize = 1024;
const ARCHIVE_BYTES: u64 = 2 * MAX_BYTES + 64 * 1024;
const TOO_LARGE: &str = "Docker usage comparison archive exceeds its maximum size";

#[derive(Deserialize, Serialize)]
pub struct Archive<R = Report> {
    kind: String,
    schema_version: u8,
    pub view: ArchiveView,
    pub before: Snapshot<R>,
    pub after: Snapshot<R>,
}

#[derive(Deserialize, Serialize)]
pub struct Snapshot<R> {
    pub name: String,
    pub report: R,
}

#[derive(Deserialize, Serialize)]
pub struct ArchiveView {
    pub sort: Sort,
    pub query: String,
    pub changes_only: bool,
}

impl Archive {
    pub fn open(path: &Path) -> Result<Self> {
        let bytes = read_bounded(path, ARCHIVE_BYTES, TOO_LARGE)?;
        let archive: Self =
            serde_json::from_slice(&bytes).context("Invalid Docker usage comparison archive")?;
        ensure!(
            archive.kind == ARCHIVE_KIND,
            "Choose a Docker usage comparison archive"
        );
        ensure!(
            archive.schema_version == VERSION,
            "Unsupported Docker usage comparison archive version {}",
            archive.schema_version
        );
        for side in [&archive.before, &archive.after] {
            ensure!(
                valid_source(&side.name),
                "Invalid source name in Docker usage comparison archive"
            );
            side.report.validate()?;
        }
        archive.before.report.compare(&archive.after.report)?;
        Ok(archive)
    }
}

impl Report {
    pub fn write_comparison_archive(
        &self,
        after: &Self,
        [before_path, after_path]: [&Path; 2],
        selection: Selection<'_>,
        mut out: impl Write,
    ) -> io::Result<()> {
        self.validate().map_err(io::Error::other)?;
        after.validate().map_err(io::Error::other)?;
        self.compare(after).map_err(io::Error::other)?;
        let archive = Archive {
            kind: ARCHIVE_KIND.into(),
            schema_version: VERSION,
            view: ArchiveView {
                query: selection.query.into(),
                sort: selection.sort,
                changes_only: selection.changes_only,
            },
            before: Snapshot {
                name: source_name(before_path)?,
                report: self,
            },
            after: Snapshot {
                name: source_name(after_path)?,
                report: after,
            },
        };
        let bytes = serde_json::to_vec(&archive).map_err(io::Error::other)?;
        if bytes.len() as u64 >= ARCHIVE_BYTES {
            return Err(io::Error::new(io::ErrorKind::InvalidData, TOO_LARGE));
        }
        out.write_all(&bytes)?;
        out.write_all(b"\n")
    }
}

pub(super) fn source_name(path: &Path) -> io::Result<String> {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| valid_source(name))
        .ok_or_else(|| io::Error::other("Invalid source name for Docker usage comparison"))?;
    Ok(name)
}

pub(super) fn valid_source(name: &str) -> bool {
    !name.trim().is_empty()
        && !matches!(name, "." | "..")
        && !name.contains(['/', '\\', ':', '\0'])
        && name.len() <= MAX_SOURCE_BYTES
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::health::saved::docker_usage::{Endpoint, Row, Scope};
    use std::fs;

    fn report(port: u16) -> Report {
        Report::new(
            Endpoint {
                host: "stage.example".into(),
                user: "ops".into(),
                port,
            },
            "2026-10-25T16:00:00-07:00".parse().unwrap(),
            true,
            Scope {
                compose_project: None,
                compose_service: None,
                filter: String::new(),
            },
            Sort::Cpu,
            vec![Row {
                id: "a".repeat(64),
                name: "worker".into(),
                usage: None,
            }],
        )
    }

    #[test]
    fn validates_both_embedded_snapshots_and_keeps_the_saved_view() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("comparison.json");
        let before = report(22);
        let after = report(22);
        let mut bytes = Vec::new();
        before.write_comparison_archive(
            &after,
            [
                Path::new("results/before.json"),
                Path::new("other/after.json"),
            ],
            Selection {
                query: "worker",
                sort: Sort::Memory,
                changes_only: true,
            },
            &mut bytes,
        )?;
        fs::write(&path, &bytes)?;
        let archive = Archive::open(&path)?;
        assert_eq!(archive.before.name, "before.json");
        assert_eq!(archive.after.name, "after.json");
        assert_eq!(archive.view.query, "worker");
        assert!(archive.view.sort == Sort::Memory && archive.view.changes_only);
        assert_eq!(archive.before.report.containers[0].name, "worker");
        let mut altered: serde_json::Value = serde_json::from_slice(&bytes)?;
        altered["after"]["report"]["schema_version"] = 7.into();
        fs::write(&path, altered.to_string())?;
        assert!(
            Archive::open(&path)
                .err()
                .unwrap()
                .to_string()
                .contains("snapshot version 7")
        );
        altered["after"]["report"]["schema_version"] = 1.into();
        altered["after"]["report"]["endpoint"]["port"] = 2222.into();
        fs::write(&path, altered.to_string())?;
        assert!(
            Archive::open(&path)
                .err()
                .unwrap()
                .to_string()
                .contains("same SSH endpoint")
        );
        Ok(())
    }
}
