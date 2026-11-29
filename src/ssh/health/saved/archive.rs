use super::*;
use serde::Serialize;
use serde_json::value::{RawValue, to_raw_value};
use std::io::{self, Write};

pub(super) const KIND: &str = "w11term-ssh-health-comparison";
const VERSION: u32 = 1;

#[derive(Deserialize, Serialize)]
pub struct Archive {
    kind: String,
    schema_version: u32,
    before: Entry,
    after: Entry,
}

#[derive(Deserialize, Serialize)]
struct Entry {
    name: String,
    sample: Box<RawValue>,
}

impl Entry {
    fn read(path: &Path) -> Result<Self> {
        let data =
            String::from_utf8(read_snapshot(path)?).context("Invalid SSH Health snapshot")?;
        Ok(Self {
            name: path.file_name().map_or_else(
                || "Unnamed snapshot".into(),
                |name| display(&name.to_string_lossy()),
            ),
            sample: RawValue::from_string(data).context("Invalid SSH Health snapshot")?,
        })
    }

    fn snapshot(&self) -> Result<Snapshot> {
        ensure!(
            self.sample.get().len() as u64 <= MAX_BYTES,
            "SSH Health snapshot exceeds 8 MiB"
        );
        Snapshot::parse(self.sample.get().as_bytes())
    }
}

impl Archive {
    pub fn open(path: &Path) -> Result<Self> {
        let data = read_bounded(path, ARCHIVE_BYTES, "SSH Health comparison exceeds 17 MiB")?;
        let marker: Marker =
            serde_json::from_slice(&data).context("Invalid SSH Health comparison")?;
        ensure!(
            marker.kind.as_deref() == Some(KIND),
            "Choose an exported SSH Health comparison"
        );
        let version = marker
            .schema_version
            .context("Missing SSH Health comparison version")?;
        ensure!(
            version == VERSION,
            "Unsupported SSH Health comparison version {version}"
        );
        let archive: Self =
            serde_json::from_slice(&data).context("Invalid SSH Health comparison")?;
        ensure!(
            archive.before.name.len() <= 4096 && archive.after.name.len() <= 4096,
            "SSH Health comparison snapshot name is too long"
        );
        Ok(archive)
    }

    pub fn from_files(before: &Path, after: &Path) -> Result<Self> {
        Ok(Self {
            kind: KIND.into(),
            schema_version: VERSION,
            before: Entry::read(before).context("Reading Before SSH Health snapshot")?,
            after: Entry::read(after).context("Reading After SSH Health snapshot")?,
        })
    }

    pub(super) fn from_live(before: &Path, reading: &serde_json::Value) -> Result<Self> {
        Ok(Self {
            kind: KIND.into(),
            schema_version: VERSION,
            before: Entry::read(before).context("Opening baseline SSH Health snapshot")?,
            after: Entry {
                name: "Frozen live reading".into(),
                sample: to_raw_value(reading).context("Reading live SSH Health sample")?,
            },
        })
    }

    pub(super) fn snapshots(&self) -> Result<[Snapshot; 2]> {
        let before = self
            .before
            .snapshot()
            .context("Opening baseline SSH Health snapshot")?;
        let after = self
            .after
            .snapshot()
            .context("Opening After SSH Health snapshot")?;
        Ok([before, after])
    }

    pub(super) fn document(self) -> Result<Document> {
        let [before, after] = self.snapshots()?;
        let mut document = compare::build(&before, &after)?;
        document.archive = Some(Arc::new(self));
        Ok(document)
    }

    pub fn names(&self) -> [String; 2] {
        [&self.before, &self.after].map(|entry| display(&entry.name))
    }

    pub fn write(&self, mut output: impl Write) -> io::Result<()> {
        serde_json::to_writer_pretty(&mut output, self).map_err(io::Error::other)?;
        writeln!(output)?;
        output.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_archives_and_applies_both_size_limits() {
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(
            file.path(),
            br#"{"kind":"w11term-ssh-health-comparison","schema_version":2}"#,
        )
        .unwrap();
        assert_eq!(artifact_kind(file.path()), Some(Kind::HealthComparison));
        assert_eq!(
            Archive::open(file.path()).err().unwrap().to_string(),
            "Unsupported SSH Health comparison version 2"
        );
        file.as_file().set_len(ARCHIVE_BYTES + 1).unwrap();
        assert_eq!(
            Archive::open(file.path()).err().unwrap().to_string(),
            "SSH Health comparison exceeds 17 MiB"
        );

        let oversized = Entry {
            name: "large".into(),
            sample: to_raw_value(&"x".repeat(MAX_BYTES as usize)).unwrap(),
        };
        assert_eq!(
            oversized.snapshot().err().unwrap().to_string(),
            "SSH Health snapshot exceeds 8 MiB"
        );
    }
}
