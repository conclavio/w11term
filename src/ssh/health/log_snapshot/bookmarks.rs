use super::archive::Side;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fmt::Write as _,
    fs::{self, File},
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
};

pub type Digest = [u8; 32];
pub type Entries = BTreeMap<usize, String>;
pub const LABEL_LIMIT: usize = 120;
pub(super) const MAX_BOOKMARKS: usize = 256;
const MAX_BYTES: u64 = 1024 * 1024;
const MAX_SOURCE_CHARS: usize = 1024;

pub mod portable;
mod verified;
pub use verified::VerifiedSnapshot;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub path: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side: Option<Side>,
    pub endpoint: String,
    pub name: String,
}

impl Source {
    pub fn snapshot(path: PathBuf, header: &super::Header) -> Self {
        Self::new(path, &header.endpoint, &header.source)
    }

    pub(super) fn new(path: PathBuf, endpoint: &str, name: &str) -> Self {
        Self {
            path: std::path::absolute(&path).unwrap_or(path),
            side: None,
            endpoint: endpoint.chars().take(MAX_SOURCE_CHARS).collect(),
            name: name.chars().take(MAX_SOURCE_CHARS).collect(),
        }
    }

    fn valid(&self) -> bool {
        self.path.is_absolute()
            && self
                .path
                .to_str()
                .is_some_and(|path| path.len() <= 128 * 1024)
            && self.endpoint.chars().nth(MAX_SOURCE_CHARS).is_none()
            && self.name.chars().nth(MAX_SOURCE_CHARS).is_none()
    }
}

pub struct Snapshot {
    pub digest: Digest,
    pub source: Source,
    pub entries: Entries,
}

#[derive(Default)]
pub struct Catalog {
    pub snapshots: Vec<Snapshot>,
    pub unreadable: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Target {
    pub digest: Digest,
    pub path: PathBuf,
    pub side: Option<Side>,
    pub line: usize,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    version: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source: Option<Source>,
    entries: Entries,
}

pub enum Change {
    Save { line: usize, label: String },
    Remove { line: usize },
}

pub struct Store {
    directory: PathBuf,
}

impl Store {
    pub fn user() -> Result<Self> {
        Ok(Self {
            directory: crate::keys::data_dir()?.join("ssh-log-bookmarks"),
        })
    }

    pub fn open(&self, digest: &Digest, source: Option<&Source>) -> Result<Entries> {
        let path = self.path(digest);
        let record = self.load(&path)?;
        if let Some(source) = source
            && source.valid()
            && !record.entries.is_empty()
            && record.source.as_ref() != Some(source)
        {
            match crate::stored_json::update(&path, "SSH log bookmarks", || {
                let mut record = self.load(&path)?;
                if !record.entries.is_empty() {
                    record.source = Some(source.clone());
                }
                Ok(record)
            }) {
                Ok(updated) => return Ok(updated.entries),
                Err(error) => log::warn!("Updating saved SSH log bookmark location: {error:#}"),
            }
        }
        Ok(record.entries)
    }

    pub fn update(
        &self,
        digest: &Digest,
        change: Change,
        source: Option<&Source>,
    ) -> Result<Entries> {
        let path = self.path(digest);
        let record = crate::stored_json::update(&path, "SSH log bookmarks", || {
            let mut record = self.load(&path)?;
            match change {
                Change::Save { line, label } => {
                    let label = label.trim();
                    ensure!(
                        line != 0 && valid_label(label),
                        "Enter a bookmark name of up to {LABEL_LIMIT} characters"
                    );
                    ensure!(
                        record.entries.len() < MAX_BOOKMARKS || record.entries.contains_key(&line),
                        "This snapshot already has {MAX_BOOKMARKS} bookmarks"
                    );
                    record.entries.insert(line, label.to_owned());
                    if record.source.is_none() {
                        record.source = source.filter(|source| source.valid()).cloned();
                    }
                }
                Change::Remove { line } => {
                    record.entries.remove(&line);
                    if record.entries.is_empty() {
                        record.source = None;
                    }
                }
            }
            Ok(record)
        })?;
        Ok(record.entries)
    }

    pub fn catalog(&self) -> Result<Catalog> {
        let mut catalog = Catalog::default();
        let files = match fs::read_dir(&self.directory) {
            Ok(files) => files,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(catalog),
            Err(error) => return Err(error).context("Reading saved log bookmark files"),
        };
        for entry in files {
            let Ok(entry) = entry else {
                catalog.unreadable += 1;
                continue;
            };
            let Some(digest) = entry.file_name().to_str().and_then(filename_digest) else {
                continue;
            };
            match self.load(&entry.path()) {
                Ok(Record {
                    source: Some(source),
                    entries,
                    ..
                }) if !entries.is_empty() => {
                    catalog.snapshots.push(Snapshot {
                        digest,
                        source,
                        entries,
                    });
                }
                Err(_) => catalog.unreadable += 1,
                _ => {}
            }
        }
        catalog.snapshots.sort_by(|left, right| {
            left.source
                .path
                .cmp(&right.source.path)
                .then_with(|| left.digest.cmp(&right.digest))
        });
        Ok(catalog)
    }

    fn path(&self, digest: &Digest) -> PathBuf {
        self.directory.join(format!("{}.json", digest_hex(digest)))
    }

    fn load(&self, path: &Path) -> Result<Record> {
        let file = match File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                return Ok(Record {
                    version: 1,
                    source: None,
                    entries: Entries::new(),
                });
            }
            Err(error) => return Err(error).context("Opening SSH log bookmarks"),
        };
        let mut bytes = Vec::new();
        file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 <= MAX_BYTES,
            "SSH log bookmarks exceed their size limit"
        );
        let record: Record = serde_json::from_slice(&bytes).context("Reading SSH log bookmarks")?;
        ensure!(
            record.version == 1
                && record.entries.len() <= MAX_BOOKMARKS
                && record.source.as_ref().is_none_or(Source::valid)
                && record
                    .entries
                    .iter()
                    .all(|(&line, label)| line != 0 && valid_label(label)),
            "Invalid SSH log bookmarks"
        );
        Ok(record)
    }
}

pub fn digest_hex(digest: &Digest) -> String {
    let mut name = String::with_capacity(64);
    for byte in digest {
        write!(name, "{byte:02x}").expect("Writing to a string is infallible");
    }
    name
}

fn filename_digest(name: &str) -> Option<Digest> {
    parse_digest(name.strip_suffix(".json")?)
}

pub(super) fn parse_digest(hex: &str) -> Option<Digest> {
    if hex.len() != 64 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let mut digest = [0; 32];
    for (index, byte) in digest.iter_mut().enumerate() {
        let start = index * 2;
        *byte = u8::from_str_radix(&hex[start..start + 2], 16).ok()?;
    }
    Some(digest)
}

pub fn valid_label(label: &str) -> bool {
    !label.is_empty()
        && !label.chars().any(char::is_control)
        && label.chars().nth(LABEL_LIMIT).is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn independent_visitors_update_the_same_snapshot_without_losing_other_bookmarks() -> Result<()>
    {
        let directory = tempfile::tempdir()?;
        let reader = Store {
            directory: directory.path().into(),
        };
        let writer = Store {
            directory: directory.path().into(),
        };
        let original = [5; 32];
        writer.update(
            &original,
            Change::Save {
                line: 17,
                label: " First failure ".into(),
            },
            None,
        )?;
        reader.update(
            &original,
            Change::Save {
                line: 20001,
                label: "Recovered".into(),
            },
            None,
        )?;
        writer.update(
            &original,
            Change::Save {
                line: 17,
                label: "First worker failure".into(),
            },
            None,
        )?;

        let saved = reader.open(&original, None)?;
        assert_eq!(saved[&17], "First worker failure");
        assert_eq!(saved[&20001], "Recovered");
        assert!(reader.open(&[6; 32], None)?.is_empty());
        assert!(
            writer
                .update(
                    &original,
                    Change::Save {
                        line: 0,
                        label: "Invalid line".into()
                    },
                    None,
                )
                .is_err()
        );
        assert!(
            reader
                .update(
                    &original,
                    Change::Save {
                        line: 17,
                        label: "Invalid\nlabel".into()
                    },
                    None,
                )
                .is_err()
        );
        assert_eq!(reader.open(&original, None)?, saved);
        assert_eq!(
            reader.update(&original, Change::Remove { line: 17 }, None)?,
            Entries::from([(20001, "Recovered".into())])
        );
        Ok(())
    }

    #[test]
    fn catalog_remembers_the_latest_verified_location_and_keeps_other_records() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let store = Store {
            directory: directory.path().into(),
        };
        let digest = [5; 32];
        let original = Source {
            path: directory.path().join("original.txt"),
            side: None,
            endpoint: "test@example:22".into(),
            name: "Kernel journal".into(),
        };
        let moved = Source {
            path: directory.path().join("relocated.txt"),
            ..original.clone()
        };
        let save = || Change::Save {
            line: 108,
            label: "I/O resumed".into(),
        };
        store.update(&digest, save(), None)?;
        assert!(store.catalog()?.snapshots.is_empty());
        store.open(&digest, Some(&original))?;
        store.open(&digest, Some(&moved))?;
        store.update(&digest, save(), Some(&original))?;
        fs::write(store.path(&[6; 32]), b"invalid bookmark record")?;

        let catalog = store.catalog()?;
        assert_eq!(catalog.unreadable, 1);
        assert_eq!(catalog.snapshots.len(), 1);
        let snapshot = &catalog.snapshots[0];
        assert_eq!(snapshot.digest, digest);
        assert_eq!(snapshot.source, moved);
        assert_eq!(snapshot.entries[&108], "I/O resumed");
        assert!(serde_json::to_value(&original)?.get("side").is_none());
        let archived = Source {
            path: directory.path().join("pair.w11log"),
            side: Some(Side::After),
            ..original.clone()
        };
        store.open(&digest, Some(&archived))?;
        assert_eq!(store.catalog()?.snapshots[0].source, archived);
        // A temporary capture may share the bytes without having a durable location.
        store.open(&digest, None)?;
        assert_eq!(store.catalog()?.snapshots[0].source, archived);
        store.open(&digest, Some(&original))?;
        assert_eq!(store.catalog()?.snapshots[0].source, original);
        store.update(&digest, Change::Remove { line: 108 }, None)?;
        assert!(store.catalog()?.snapshots.is_empty());
        Ok(())
    }
}
