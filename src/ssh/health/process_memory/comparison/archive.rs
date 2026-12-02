use super::super::report::{self, FileReport, Report};
use crate::ssh::health::saved::read_bounded;
use anyhow::{Context, Result, ensure};
use chrono::SecondsFormat;
use serde::{Deserialize, Serialize};
use std::{
    io::{self, Write},
    path::Path,
};

pub(crate) const KIND: &str = "w11term-ssh-process-memory-comparison-archive";
pub(crate) const MAX_BYTES: u64 = report::MAX_BYTES * 2 + 16 * 1024;
const TOO_LARGE: &str = "SSH process memory comparison archive exceeds 272 KiB";
const MAX_NAME_BYTES: usize = 4096;
const VERSION: u32 = 1;

#[derive(Clone)]
pub struct Archive {
    pub(super) names: [String; 2],
    pub(super) reports: [Report; 2],
}

#[derive(Deserialize, Serialize)]
struct FileArchive<T> {
    kind: T,
    schema_version: u32,
    before: Entry<T>,
    after: Entry<T>,
}

#[derive(Deserialize, Serialize)]
struct Entry<T> {
    name: T,
    report: FileReport<T>,
}

impl Archive {
    pub(super) fn open(path: &Path) -> Result<Self> {
        let data = read_bounded(path, MAX_BYTES, TOO_LARGE)?;
        let file: FileArchive<String> = serde_json::from_slice(&data)
            .context("Reading the SSH process memory comparison archive")?;
        ensure!(
            file.kind == KIND,
            "Choose a saved SSH process memory comparison archive"
        );
        ensure!(
            file.schema_version == VERSION,
            "Unsupported SSH process memory comparison archive version {}",
            file.schema_version
        );
        let (before_name, before) = file
            .before
            .open()
            .context("Opening the embedded Before memory report")?;
        let (after_name, after) = file
            .after
            .open()
            .context("Opening the embedded After memory report")?;
        Ok(Self {
            names: [before_name, after_name],
            reports: [before, after],
        })
    }

    pub fn write(&self, mut output: impl Write) -> io::Result<()> {
        let timestamps = self.reports.each_ref().map(|report| {
            report
                .sampled_at
                .to_rfc3339_opts(SecondsFormat::AutoSi, false)
        });
        let entry = |index: usize| -> Result<Entry<&str>> {
            let name = &self.names[index];
            validate_name(name)?;
            Ok(Entry {
                name,
                report: self.reports[index].file_report(timestamps[index].as_str())?,
            })
        };
        let file = FileArchive {
            kind: KIND,
            schema_version: VERSION,
            before: entry(0).map_err(io::Error::other)?,
            after: entry(1).map_err(io::Error::other)?,
        };
        let data = serde_json::to_vec_pretty(&file)?;
        if data.len() as u64 >= MAX_BYTES {
            return Err(io::Error::other(TOO_LARGE));
        }
        output.write_all(&data)?;
        writeln!(output)?;
        output.flush()
    }
}

impl Entry<String> {
    fn open(self) -> Result<(String, Report)> {
        validate_name(&self.name)?;
        Ok((
            filename(&self.name).to_owned(),
            Report::from_file_report(self.report)?,
        ))
    }
}

pub(super) fn source_name(path: &Path) -> String {
    filename(
        &path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy(),
    )
    .to_owned()
}

fn filename(name: &str) -> &str {
    name.rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or("Unnamed memory report")
}

fn validate_name(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty() && name.len() <= MAX_NAME_BYTES,
        "Invalid memory report name in the comparison archive"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{diagnostic_history::Kind, ssh::health::saved::artifact_kind};
    use chrono::DateTime;
    use std::{fs, num::NonZeroU32, sync::Arc};

    #[test]
    fn validates_embedded_reports_and_bounds_the_archive() -> Result<()> {
        let timestamp = DateTime::parse_from_rfc3339("2026-11-01T01:00:08.123456789-08:00")?;
        let report = Report::new(
            ("server.example", "ops", 22),
            (NonZeroU32::new(42).unwrap(), 7),
            timestamp,
            true,
            Arc::new(crate::ssh::health::process_memory::parse(
                b"w11term-health-process-memory-v1\nVmRSS\t0\nend\n",
            )?),
        );
        let archive = Archive {
            names: ["before.json".into(), "after.json".into()],
            reports: [report.clone(), report],
        };
        let file = tempfile::NamedTempFile::new()?;
        archive.write(file.reopen()?)?;
        assert_eq!(
            artifact_kind(file.path()),
            Some(Kind::HealthProcessMemoryComparison)
        );
        let opened = Archive::open(file.path())?;
        assert_eq!(opened.names, archive.names);
        assert_eq!(opened.reports[1].sampled_at, timestamp);
        assert_eq!(opened.reports[1].sampled_at.offset(), timestamp.offset());
        assert!(opened.reports[1].stale);

        let mut data: serde_json::Value = serde_json::from_reader(file.reopen()?)?;
        data["schema_version"] = 2.into();
        fs::write(file.path(), data.to_string())?;
        assert!(Archive::open(file.path()).is_err());
        data["schema_version"] = VERSION.into();
        data["before"]["name"] = "C:\\private\\before.json".into();
        fs::write(file.path(), data.to_string())?;
        assert_eq!(Archive::open(file.path())?.names[0], "before.json");
        data["after"]["report"]["reading"] = "C:\\private\\after.json".into();
        fs::write(file.path(), data.to_string())?;
        assert!(
            format!("{:#}", Archive::open(file.path()).err().unwrap())
                .contains("embedded After memory report")
        );
        file.as_file().set_len(MAX_BYTES + 1)?;
        assert!(artifact_kind(file.path()).is_none());
        assert!(Archive::open(file.path()).is_err());
        Ok(())
    }
}
