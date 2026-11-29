use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs::File,
    io::{ErrorKind, Read},
    path::PathBuf,
};

const MAX_PINS: usize = 24;
const MAX_BYTES: u64 = 256 * 1024;
const LABEL: &str = "command palette pins";

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Menu,
    Profile,
    Action,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Entry {
    pub kind: Kind,
    pub key: String,
    pub label: String,
}

impl Entry {
    pub fn identity(&self) -> (Kind, &str) {
        (self.kind, &self.key)
    }

    fn valid(&self) -> bool {
        [&self.key, &self.label].into_iter().all(|text| {
            !text.trim().is_empty() && text.len() <= 2048 && !text.chars().any(char::is_control)
        })
    }
}

#[derive(Deserialize, Serialize)]
struct Document {
    version: u8,
    entries: Vec<Entry>,
}

pub struct Store {
    path: PathBuf,
}

impl Store {
    pub fn user() -> Result<Self> {
        Ok(Self {
            path: crate::keys::data_dir()?.join("palette-pins.json"),
        })
    }

    fn load(&self) -> Result<Document> {
        let file = match File::open(&self.path) {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                return Ok(Document {
                    version: 1,
                    entries: Vec::new(),
                });
            }
            Err(error) => return Err(error).context("Opening command palette pins"),
        };
        let mut bytes = Vec::new();
        file.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 <= MAX_BYTES,
            "Command palette pins file is too large"
        );
        let document: Document =
            serde_json::from_slice(&bytes).context("Reading command palette pins")?;
        let mut seen = HashSet::new();
        ensure!(
            document.version == 1
                && document.entries.len() <= MAX_PINS
                && document
                    .entries
                    .iter()
                    .all(|entry| entry.valid() && seen.insert(entry.identity())),
            "Command palette pins file has invalid entries"
        );
        Ok(document)
    }

    pub fn list(&self) -> Result<Vec<Entry>> {
        Ok(self.load()?.entries)
    }

    pub fn set(&self, entry: Entry, pinned: bool) -> Result<Vec<Entry>> {
        ensure!(entry.valid(), "Invalid command palette pin");
        let document = crate::stored_json::update(&self.path, LABEL, || {
            let mut document = self.load()?;
            let index = document
                .entries
                .iter()
                .position(|existing| existing.identity() == entry.identity());
            match (pinned, index) {
                (true, None) => {
                    ensure!(
                        document.entries.len() < MAX_PINS,
                        "Unpin an action before adding another"
                    );
                    document.entries.push(entry);
                }
                (false, Some(index)) => {
                    document.entries.remove(index);
                }
                _ => {}
            }
            Ok(document)
        })?;
        Ok(document.entries)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(kind: Kind, key: &str, label: &str) -> Entry {
        Entry {
            kind,
            key: key.into(),
            label: label.into(),
        }
    }

    #[test]
    fn preserves_pin_order_and_merges_explicit_edits_from_two_windows() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pins.json");
        let first = Store { path: path.clone() };
        let other = Store { path };
        assert!(first.list().unwrap().is_empty());
        assert!(other.list().unwrap().is_empty());
        let action = entry(Kind::Menu, "Settings", "Settings");
        let profile = entry(Kind::Profile, "Settings", "New tab with Settings");
        first.set(action.clone(), true).unwrap();
        other.set(profile.clone(), true).unwrap();
        let renamed = entry(Kind::Menu, "Settings", "Open Settings");
        assert_eq!(
            first.set(renamed.clone(), true).unwrap(),
            [action, profile.clone()]
        );
        assert_eq!(
            first.set(renamed, false).unwrap().as_slice(),
            std::slice::from_ref(&profile)
        );
        assert_eq!(other.list().unwrap(), [profile]);
    }

    #[test]
    fn invalid_catalog_does_not_get_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pins.json");
        let bad = br#"{"version":1,"entries":[{"kind":"action","key":"rename_tab","label":"Rename"},{"kind":"action","key":"rename_tab","label":"Other"}]}"#;
        std::fs::write(&path, bad).unwrap();
        let store = Store { path: path.clone() };
        assert!(
            store
                .set(entry(Kind::Menu, "Settings", "Settings"), true)
                .is_err()
        );
        assert_eq!(std::fs::read(path).unwrap(), bad);
    }
}
