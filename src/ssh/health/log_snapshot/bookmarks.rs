use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fmt::Write as _,
    fs::File,
    io::{ErrorKind, Read},
    path::PathBuf,
};

pub type Digest = [u8; 32];
pub type Entries = BTreeMap<usize, String>;
pub const LABEL_LIMIT: usize = 120;
const MAX_BOOKMARKS: usize = 256;
const MAX_BYTES: u64 = 256 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    version: u8,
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

    pub fn list(&self, digest: &Digest) -> Result<Entries> {
        self.load(self.path(digest)).map(|record| record.entries)
    }

    pub fn update(&self, digest: &Digest, change: Change) -> Result<Entries> {
        let path = self.path(digest);
        let record = crate::stored_json::update(&path, "SSH log bookmarks", || {
            let mut record = self.load(path.clone())?;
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
                }
                Change::Remove { line } => {
                    record.entries.remove(&line);
                }
            }
            Ok(record)
        })?;
        Ok(record.entries)
    }

    fn path(&self, digest: &Digest) -> PathBuf {
        let mut name = String::with_capacity(69);
        for byte in digest {
            write!(name, "{byte:02x}").expect("Writing to a string is infallible");
        }
        name.push_str(".json");
        self.directory.join(name)
    }

    fn load(&self, path: PathBuf) -> Result<Record> {
        let file = match File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                return Ok(Record {
                    version: 1,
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
                && record
                    .entries
                    .iter()
                    .all(|(&line, label)| line != 0 && valid_label(label)),
            "Invalid SSH log bookmarks"
        );
        Ok(record)
    }
}

fn valid_label(label: &str) -> bool {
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
        )?;
        reader.update(
            &original,
            Change::Save {
                line: 20001,
                label: "Recovered".into(),
            },
        )?;
        writer.update(
            &original,
            Change::Save {
                line: 17,
                label: "First worker failure".into(),
            },
        )?;

        let saved = reader.list(&original)?;
        assert_eq!(saved[&17], "First worker failure");
        assert_eq!(saved[&20001], "Recovered");
        assert!(reader.list(&[6; 32])?.is_empty());
        assert!(
            writer
                .update(
                    &original,
                    Change::Save {
                        line: 0,
                        label: "Invalid line".into()
                    }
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
                    }
                )
                .is_err()
        );
        assert_eq!(reader.list(&original)?, saved);
        assert_eq!(
            reader.update(&original, Change::Remove { line: 17 })?,
            Entries::from([(20001, "Recovered".into())])
        );
        Ok(())
    }
}
