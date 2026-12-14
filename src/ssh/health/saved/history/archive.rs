use super::{SavedHistory, Side, display, read_history};
use crate::ssh::health::saved::{HISTORY_BYTES, Marker, read_bounded};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use std::{
    io::{self, BufWriter, Write},
    path::Path,
};

pub(in crate::ssh::health::saved) const ARCHIVE_KIND: &str =
    "w11term-ssh-health-history-comparison-archive";
pub(in crate::ssh::health::saved) const ARCHIVE_FILE_LIMIT: u64 = 35 * 1024 * 1024;
pub const TIMED_RECORDING_NAME: &str = "Timed recording";
pub const RECENT_HISTORY_NAME: &str = "Frozen live history";
const VERSION: u32 = 1;
const MAX_NAME_BYTES: usize = 4096;

pub struct ComparisonArchive {
    entries: [Entry; 2],
}

#[derive(Deserialize, Serialize)]
struct Entry {
    name: String,
    history: Box<RawValue>,
}

#[derive(Deserialize)]
struct Entries {
    before: Entry,
    after: Entry,
}

#[derive(Serialize)]
struct Document<'a> {
    kind: &'static str,
    schema_version: u32,
    before: &'a Entry,
    after: &'a Entry,
}

impl ComparisonArchive {
    pub(super) fn from_files(before: &Path, after: &Path) -> Result<Self> {
        Ok(Self {
            entries: [
                Entry::read(before).context("Reading the before history")?,
                Entry::read(after).context("Reading the after history")?,
            ],
        })
    }

    pub(super) fn from_recording(
        baseline: &Path,
        name: &'static str,
        data: Vec<u8>,
    ) -> Result<Self> {
        Ok(Self {
            entries: [
                Entry::read(baseline).context("Reading the baseline history")?,
                Entry::from_bytes(name.into(), data).context("Reading the captured history")?,
            ],
        })
    }

    pub(super) fn open(path: &Path) -> Result<Self> {
        let data = read_bounded(
            path,
            ARCHIVE_FILE_LIMIT,
            "SSH Health history comparison exceeds 35 MiB",
        )?;
        let marker: Marker = serde_json::from_slice(&data)
            .context("Reading the SSH Health history comparison archive")?;
        ensure!(
            marker.kind.as_deref() == Some(ARCHIVE_KIND),
            "Choose a reopenable SSH Health history comparison archive"
        );
        ensure!(
            marker.schema_version == Some(VERSION),
            "Unsupported SSH Health history comparison archive version"
        );
        let Entries {
            mut before,
            mut after,
        } = serde_json::from_slice(&data)
            .context("Reading the SSH Health history comparison archive entries")?;
        for entry in [&mut before, &mut after] {
            ensure!(
                entry.name.len() <= MAX_NAME_BYTES,
                "SSH Health history comparison name is too long"
            );
            entry.name = entry
                .name
                .rsplit(['/', '\\'])
                .next()
                .filter(|name| !name.is_empty())
                .map_or_else(|| "Unnamed history".into(), display);
        }
        Ok(Self {
            entries: [before, after],
        })
    }

    pub(super) fn histories(&self) -> Result<[SavedHistory; 2]> {
        Ok([
            self.entries[0]
                .parse()
                .context("Reading the before history")?,
            self.entries[1]
                .parse()
                .context("Reading the after history")?,
        ])
    }

    pub fn names(&self) -> [&str; 2] {
        self.entries.each_ref().map(|entry| entry.name.as_str())
    }

    pub fn history_bytes(&self, side: Side) -> &[u8] {
        let index = match side {
            Side::Before => 0,
            Side::After => 1,
        };
        self.entries[index].history.get().as_bytes()
    }

    pub fn write(&self, output: impl Write, swapped: bool) -> io::Result<()> {
        let [before, after] = if swapped {
            [&self.entries[1], &self.entries[0]]
        } else {
            self.entries.each_ref()
        };
        let doc = Document {
            kind: ARCHIVE_KIND,
            schema_version: VERSION,
            before,
            after,
        };
        let mut output = BufWriter::new(output);
        serde_json::to_writer_pretty(&mut output, &doc).map_err(io::Error::other)?;
        writeln!(output)?;
        output.flush()
    }
}

impl Entry {
    fn read(path: &Path) -> Result<Self> {
        let name = path.file_name().map_or_else(
            || "Unnamed history".into(),
            |name| display(&name.to_string_lossy()),
        );
        Self::from_bytes(name, read_history(path)?)
    }

    fn from_bytes(name: String, data: Vec<u8>) -> Result<Self> {
        ensure!(
            data.len() as u64 <= HISTORY_BYTES,
            "SSH Health history exceeds 17 MiB"
        );
        let data = String::from_utf8(data).context("Decoding UTF-8 SSH Health history")?;
        Ok(Self {
            name,
            history: RawValue::from_string(data).context("Reading SSH Health history JSON")?,
        })
    }

    fn parse(&self) -> Result<SavedHistory> {
        ensure!(
            self.history.get().len() as u64 <= HISTORY_BYTES,
            "SSH Health history exceeds 17 MiB"
        );
        SavedHistory::parse(self.history.get().as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{diagnostic_history::Kind, ssh::health::saved::artifact_kind};

    #[test]
    fn recognizes_archives_and_bounds_the_envelope_and_embedded_histories() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let marker = serde_json::json!({"kind": ARCHIVE_KIND, "schema_version": 2});
        std::fs::write(file.path(), marker.to_string()).unwrap();
        assert_eq!(
            artifact_kind(file.path()),
            Some(Kind::HealthHistoryComparison)
        );
        assert_eq!(
            ComparisonArchive::open(file.path())
                .err()
                .unwrap()
                .to_string(),
            "Unsupported SSH Health history comparison archive version"
        );
        file.as_file().set_len(ARCHIVE_FILE_LIMIT + 1).unwrap();
        assert_eq!(
            ComparisonArchive::open(file.path())
                .err()
                .unwrap()
                .to_string(),
            "SSH Health history comparison exceeds 35 MiB"
        );
        let entry = Entry {
            name: "big.json".into(),
            history: serde_json::value::to_raw_value(&"x".repeat(HISTORY_BYTES as usize)).unwrap(),
        };
        assert_eq!(
            entry.parse().err().unwrap().to_string(),
            "SSH Health history exceeds 17 MiB"
        );
    }
}
