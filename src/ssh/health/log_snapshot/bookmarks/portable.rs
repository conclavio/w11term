use super::{Digest, Entries, MAX_BOOKMARKS, Source, Store, digest_hex, valid_label};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::btree_map::Entry,
    io::{self, Read, Write},
    ops::RangeInclusive,
};

const FORMAT: &str = "w11term-ssh-log-bookmarks";
const VERSION: u8 = 1;
pub(in crate::ssh::health::log_snapshot) const MAX_FILE_BYTES: u64 = 256 * 1024;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct File<T> {
    format: T,
    schema_version: u8,
    snapshot_sha256: String,
    bookmarks: Vec<Bookmark<T>>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Bookmark<T> {
    line: usize,
    label: T,
}

#[derive(Clone, Default)]
pub struct Imported {
    pub entries: Entries,
    pub added: usize,
    pub unchanged: usize,
    pub conflicts: usize,
}

pub fn write(mut output: impl Write, digest: &Digest, entries: &Entries) -> io::Result<()> {
    if !(1..=MAX_BOOKMARKS).contains(&entries.len())
        || entries
            .iter()
            .any(|(&line, label)| line == 0 || !valid_label(label))
    {
        return Err(io::Error::other("Invalid bookmarks for export"));
    }
    let file = File {
        format: FORMAT,
        schema_version: VERSION,
        snapshot_sha256: digest_hex(digest),
        bookmarks: entries
            .iter()
            .map(|(&line, label)| Bookmark {
                line,
                label: label.as_str(),
            })
            .collect(),
    };
    serde_json::to_writer_pretty(&mut output, &file)?;
    writeln!(output)?;
    output.flush()
}

impl Store {
    /// Merge a bookmark file into the matching snapshot's local bookmarks.
    pub fn import(
        &self,
        input: impl Read,
        digest: &Digest,
        retained: RangeInclusive<usize>,
        source: Option<&Source>,
    ) -> Result<Imported> {
        self.import_checked(input, digest, retained, source, || Ok(()))
    }

    pub(in crate::ssh::health::log_snapshot) fn import_checked(
        &self,
        input: impl Read,
        digest: &Digest,
        retained: RangeInclusive<usize>,
        source: Option<&Source>,
        check: impl FnOnce() -> Result<()>,
    ) -> Result<Imported> {
        let entries = read(input, digest, retained)?;
        let path = self.path(digest);
        let mut imported = Imported::default();
        let record = crate::stored_json::update(&path, "SSH log bookmarks", || {
            let mut record = self.load(&path)?;
            check()?;
            for (line, label) in entries {
                match record.entries.entry(line) {
                    Entry::Vacant(entry) => {
                        entry.insert(label);
                        imported.added += 1;
                    }
                    Entry::Occupied(entry) if *entry.get() == label => imported.unchanged += 1,
                    Entry::Occupied(_) => imported.conflicts += 1,
                }
            }
            ensure!(
                record.entries.len() <= MAX_BOOKMARKS,
                "Import would exceed the limit of {MAX_BOOKMARKS} bookmarks for this snapshot"
            );
            if record.source.is_none() {
                record.source = source.filter(|source| source.valid()).cloned();
            }
            Ok(record)
        })?;
        imported.entries = record.entries;
        Ok(imported)
    }
}

pub(in crate::ssh::health::log_snapshot) fn read(
    input: impl Read,
    digest: &Digest,
    retained: RangeInclusive<usize>,
) -> Result<Entries> {
    let mut bytes = Vec::new();
    input.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_FILE_BYTES,
        "The bookmark file is too large"
    );
    let file: File<String> =
        serde_json::from_slice(&bytes).context("Reading the SSH log bookmark file")?;
    ensure!(
        file.format == FORMAT && file.schema_version == VERSION,
        "Unsupported SSH log bookmark format or version"
    );
    ensure!(
        file.snapshot_sha256
            .eq_ignore_ascii_case(&digest_hex(digest)),
        "The bookmark file belongs to a different SSH log snapshot"
    );
    ensure!(
        (1..=MAX_BOOKMARKS).contains(&file.bookmarks.len()),
        "A bookmark file must contain 1 to {MAX_BOOKMARKS} bookmarks"
    );
    let mut entries = Entries::new();
    for Bookmark { line, label } in file.bookmarks {
        ensure!(
            line != 0 && retained.contains(&line),
            "The original line {line} is unavailable in this snapshot"
        );
        let label = label.trim();
        ensure!(valid_label(label), "Invalid bookmark name at line {line}");
        ensure!(
            entries.insert(line, label.to_owned()).is_none(),
            "The bookmark file lists line {line} more than once"
        );
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::health::log_snapshot::bookmarks::Change;
    use serde_json::json;

    #[test]
    fn round_trips_and_merges_while_keeping_existing_local_labels() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let store = Store {
            directory: directory.path().to_owned(),
        };
        let digest = [44; 32];
        let source = Source {
            path: directory.path().join("local-only.txt"),
            side: None,
            endpoint: "private@host:22".into(),
            name: "System journal".into(),
        };
        let mut output = Vec::new();
        let shared = [
            (1002, "Boot".into()),
            (1003, "Shared name".into()),
            (1005, "雪".into()),
        ]
        .into();
        write(&mut output, &digest, &shared)?;
        let expected = serde_json::from_slice::<serde_json::Value>(&output)?;
        assert_eq!(
            expected,
            json!({
                "format": FORMAT,
                "schema_version": VERSION,
                "snapshot_sha256": digest_hex(&digest),
                "bookmarks": [
                    {"line":1002, "label":"Boot"}, {"line":1003, "label":"Shared name"}, {"line":1005, "label":"雪"}
                ]
            })
        );
        for (line, label) in [(1002, "Boot"), (1003, "Local name"), (1004, "Local only")] {
            store.update(
                &digest,
                Change::Save {
                    line,
                    label: label.into(),
                },
                Some(&source),
            )?;
        }
        let imported = store.import(&output[..], &digest, 1001..=1010, Some(&source))?;
        assert_eq!(
            (imported.added, imported.unchanged, imported.conflicts),
            (1, 1, 1)
        );
        assert_eq!(imported.entries[&1003], "Local name");
        assert_eq!(imported.entries[&1004], "Local only");
        assert_eq!(imported.entries[&1005], "雪");
        assert_eq!(store.open(&digest, None)?, imported.entries);
        assert_eq!(store.catalog()?.snapshots[0].source, source);
        Ok(())
    }

    #[test]
    fn rejects_replaced_snapshots_and_bad_lines_without_merging_any_entries() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let store = Store {
            directory: directory.path().to_owned(),
        };
        let digest = [31; 32];
        let contents = |rows| {
            serde_json::to_vec(&json!({
                "format": FORMAT,
                "schema_version": VERSION,
                "snapshot_sha256": digest_hex(&digest),
                "bookmarks": rows
            }))
        };
        let good = json!({"line": 21, "label": "Boot"});
        let good_file = contents(vec![good.clone()])?;
        let wrong_digest = store.import(&good_file[..], &[32; 32], 20..=25, None);
        assert!(
            wrong_digest
                .err()
                .unwrap()
                .to_string()
                .contains("different SSH log snapshot")
        );
        for bad in [
            good.clone(),
            json!({"line": 26, "label": "Outside"}),
            json!({"line": 22, "label": "   "}),
        ] {
            let malformed = contents(vec![good.clone(), bad])?;
            assert!(
                store
                    .import(&malformed[..], &digest, 20..=25, None)
                    .is_err()
            );
        }
        assert!(store.open(&digest, None)?.is_empty());
        assert!(store.open(&[32; 32], None)?.is_empty());
        Ok(())
    }

    #[test]
    fn capacity_failure_preserves_the_entire_local_set() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let store = Store {
            directory: directory.path().to_owned(),
        };
        let digest = [9; 32];
        let original: Entries = (1..=MAX_BOOKMARKS)
            .map(|line| (line, format!("Local {line}")))
            .collect();
        std::fs::write(
            store.path(&digest),
            serde_json::to_vec(&super::super::Record {
                version: 1,
                source: None,
                entries: original.clone(),
            })?,
        )?;
        let incoming = [(MAX_BOOKMARKS + 1, "Shared".into())].into();
        let mut output = Vec::new();
        write(&mut output, &digest, &incoming)?;
        let result = store.import(&output[..], &digest, 1..=MAX_BOOKMARKS + 1, None);
        assert!(result.err().unwrap().to_string().contains("would exceed"));
        assert_eq!(store.open(&digest, None)?, original);
        Ok(())
    }
}
