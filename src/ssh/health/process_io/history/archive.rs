use super::{Report, read_bounded};
use crate::diagnostic_text::safe_text;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    io::{self, Write},
    path::Path,
};

pub const ARCHIVE_KIND: &str = "w11term-ssh-process-storage-comparison-archive";
pub const ARCHIVE_MAX_BYTES: u64 = 128 * 1024;
const VERSION: u32 = 1;
const MAX_NAME_BYTES: usize = 4096;
const TOO_LARGE: &str = "Process storage history comparison exceeds 128 KiB";

#[derive(Deserialize, Serialize)]
pub struct Archive {
    kind: String,
    schema_version: u32,
    pub before: ArchiveEntry,
    pub after: ArchiveEntry,
}

#[derive(Deserialize, Serialize)]
pub struct ArchiveEntry {
    pub name: String,
    pub history: Report,
}

impl Archive {
    pub fn new([before, after]: [(&str, &Report); 2]) -> Self {
        Self {
            kind: ARCHIVE_KIND.into(),
            schema_version: VERSION,
            before: ArchiveEntry::new(before),
            after: ArchiveEntry::new(after),
        }
    }

    pub fn open(path: &Path) -> Result<Self> {
        let bytes = read_bounded(path, ARCHIVE_MAX_BYTES, TOO_LARGE)?;
        let mut archive: Self =
            serde_json::from_slice(&bytes).context("Reading the process storage comparison")?;
        ensure!(
            archive.kind == ARCHIVE_KIND && archive.schema_version == VERSION,
            "Unsupported process storage comparison format"
        );
        for (entry, side) in [
            (&mut archive.before, "Before"),
            (&mut archive.after, "After"),
        ] {
            ensure!(
                entry.name.len() <= MAX_NAME_BYTES,
                "Process storage comparison entry name is too long"
            );
            entry
                .history
                .validate()
                .with_context(|| format!("Invalid {side} storage history"))?;
            entry.name = filename(&entry.name);
        }
        Ok(archive)
    }

    pub fn write(&self, mut output: impl Write) -> io::Result<()> {
        self.before.history.validate().map_err(io::Error::other)?;
        self.after.history.validate().map_err(io::Error::other)?;
        let bytes = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        if bytes.len() as u64 >= ARCHIVE_MAX_BYTES {
            return Err(io::Error::other(TOO_LARGE));
        }
        output.write_all(&bytes)?;
        writeln!(output)?;
        output.flush()
    }
}

impl ArchiveEntry {
    fn new((name, history): (&str, &Report)) -> Self {
        Self {
            name: filename(name),
            history: history.clone(),
        }
    }
}

fn filename(name: &str) -> String {
    let name = name
        .rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or("Unnamed history");
    safe_text(name)
        .replace('\\', "�")
        .chars()
        .take(255)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::health::process_io::history::{Report, Status};
    use std::num::NonZeroU32;

    #[test]
    fn rejects_oversized_archives_unknown_versions_and_invalid_embedded_histories() {
        let time = chrono::DateTime::parse_from_rfc3339("2026-11-01T01:00:08-08:00").unwrap();
        let report = Report::new(
            ("server.example", "worker", 22),
            (NonZeroU32::new(42).unwrap(), 7),
            time,
            Status::Paused,
            std::array::from_fn(|_| None),
        );
        let archive = Archive::new([
            ("C:\\secret\\before.json", &report),
            ("Current recording", &report),
        ]);
        let file = tempfile::NamedTempFile::new().unwrap();
        archive.write(file.reopen().unwrap()).unwrap();
        assert_eq!(
            crate::ssh::health::saved::artifact_kind(file.path()),
            Some(crate::diagnostic_history::Kind::HealthProcessStorageComparison)
        );
        let opened = Archive::open(file.path()).unwrap();
        assert_eq!(opened.before.name, "before.json");
        assert_eq!(opened.after.name, "Current recording");
        let mut data = serde_json::to_value(archive).unwrap();
        data["schema_version"] = 2.into();
        std::fs::write(file.path(), data.to_string()).unwrap();
        assert!(Archive::open(file.path()).is_err());
        data["schema_version"] = 1.into();
        data["after"]["history"]["bucket_seconds"] = 6.into();
        std::fs::write(file.path(), data.to_string()).unwrap();
        assert!(Archive::open(file.path()).is_err());
        file.as_file().set_len(ARCHIVE_MAX_BYTES + 1).unwrap();
        assert!(Archive::open(file.path()).is_err());
    }
}
