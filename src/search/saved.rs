//! Only explicitly named queries persist. Pane history and results stay in memory.
use super::{MAX_QUERY_BYTES, SearchOptions};
use crate::protected_list::Store;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const LIMIT: usize = 64;
const STORE: Store<Entry> = Store {
    label: "saved searches",
    magic: b"W11TERM-FIND-1\n",
    max_bytes: 1024 * 1024,
    validate,
};

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Query {
    pub query: String,
    pub options: SearchOptions,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub id: u64,
    pub name: String,
    pub search: Query,
}

fn path() -> Result<PathBuf> {
    Ok(crate::keys::data_dir()?.join("find-searches.dpapi"))
}

pub fn list() -> Result<Vec<Entry>> {
    STORE.load(&path()?)
}

pub fn check_name(entries: &[Entry], original: Option<u64>, name: &str) -> Result<()> {
    ensure!(
        original.is_some() || entries.len() < LIMIT,
        "Remove a saved search first. You can keep up to {LIMIT}."
    );
    let name = name.trim();
    ensure!(
        !name.is_empty() && name.chars().count() <= 80 && !name.chars().any(char::is_control),
        "Enter a single-line name of up to 80 characters."
    );
    let key = name.to_lowercase();
    ensure!(
        !entries
            .iter()
            .any(|e| Some(e.id) != original && e.name.to_lowercase() == key),
        "This name is already in use."
    );
    Ok(())
}

impl Query {
    pub fn check_text(&self) -> Result<()> {
        ensure!(!self.query.is_empty(), "Enter a query in Find to save it.");
        ensure!(
            self.query.len() <= MAX_QUERY_BYTES && !self.query.contains(['\0', '\n', '\r']),
            "Use a single line of up to {MAX_QUERY_BYTES} UTF-8 bytes."
        );
        Ok(())
    }
}

fn validate(entries: &[Entry]) -> Result<()> {
    ensure!(entries.len() <= LIMIT, "Too many saved searches.");
    for (i, entry) in entries.iter().enumerate() {
        let earlier = &entries[..i];
        ensure!(
            !earlier.iter().any(|e| e.id == entry.id),
            "Duplicate saved search ID."
        );
        check_name(earlier, None, &entry.name)?;
        entry.search.check_text()?;
        ensure!(
            entry.search.options.compile(&entry.search.query).is_ok(),
            "Fix the regular expression in Find before saving it."
        );
    }
    Ok(())
}

pub enum Change {
    Save {
        original: Option<u64>,
        name: String,
        search: Query,
    },
    Remove(u64),
}

impl Change {
    pub fn apply(self) -> Result<Vec<Entry>> {
        self.apply_at(&path()?)
    }

    fn apply_at(self, path: &Path) -> Result<Vec<Entry>> {
        STORE.update(path, |entries| {
            // A successful edit gets a fresh ID. Another window may still hold the
            // old revision, even if the user only changed capitalization.
            let previous = match &self {
                Self::Save { original, .. } => *original,
                Self::Remove(id) => Some(*id),
            };
            if let Some(id) = previous {
                let index = entries
                    .iter()
                    .position(|e| e.id == id)
                    .context("Search changed or removed. Reopen saved searches to refresh.")?;
                entries.remove(index);
            }
            if let Self::Save { name, search, .. } = self {
                entries.push(Entry {
                    id: rand::random(),
                    name: name.trim().into(),
                    search,
                });
                entries.sort_by_cached_key(|e| e.name.to_lowercase());
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pattern(text: &str) -> Query {
        Query {
            query: text.into(),
            options: SearchOptions {
                regex: true,
                sensitive: true,
                whole_word: true,
            },
        }
    }

    #[test]
    fn named_find_preserves_pattern_and_flags_under_dpapi() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("find.dpapi");
        let q = pattern(r" café (?<job>\d+) ");
        let save = |name: &str| {
            Change::Save {
                original: None,
                name: name.into(),
                search: q.clone(),
            }
            .apply_at(&path)
        };
        let id = save("  Résumé  ")?[0].id;
        let raw = std::fs::read(&path)?;
        for text in ["Résumé", "café"] {
            assert!(!raw.windows(text.len()).any(|w| w == text.as_bytes()));
        }
        assert!(save("RÉSUMÉ").is_err());
        let entries = STORE.load(&path)?;
        assert_eq!(entries[0].search, q);
        assert_eq!(entries[0].name, "Résumé");
        assert_eq!(save("Alerts")?[0].name, "Alerts");
        Change::Remove(id).apply_at(&path)?;
        save("Résumé")?;
        assert!(Change::Remove(id).apply_at(&path).is_err());
        assert_eq!(STORE.load(&path)?.len(), 2);
        std::fs::write(&path, b"unknown version")?;
        assert!(save("keep original").is_err());
        assert_eq!(std::fs::read(&path)?, b"unknown version");
        Ok(())
    }

    #[test]
    fn saved_find_updates_do_not_overwrite_concurrent_edits_or_lose_the_original() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("saved.dpapi");
        let save = |original, name: &str, text: &str| {
            Change::Save {
                original,
                name: name.into(),
                search: pattern(text),
            }
            .apply_at(&path)
        };
        let id = save(None, "Jobs", "v1")?[0].id;
        save(None, "Warnings", "warn")?;
        let before = std::fs::read(&path)?;
        assert!(save(Some(id), "warnings", "v2").is_err());
        assert!(save(Some(id), "Jobs", "(").is_err());
        assert_eq!(std::fs::read(&path)?, before);
        let fresh = save(Some(id), "JOBS", "v2")?[0].id;
        assert_ne!(id, fresh);
        assert!(save(Some(id), "Overwritten", "v3").is_err());
        assert!(Change::Remove(id).apply_at(&path).is_err());
        let edited = save(Some(fresh), "Deploys", "v2")?;
        assert_eq!(edited.len(), 2);
        assert_eq!(edited[0].name, "Deploys");
        assert_eq!(edited[0].search, pattern("v2"));
        assert_eq!(edited[1].name, "Warnings");
        Ok(())
    }

    #[test]
    fn invalid_saved_find_entries_are_rejected_without_quoting_the_query() {
        for text in ["", "a\nb", "private(", &"x".repeat(MAX_QUERY_BYTES + 1)] {
            let e = Entry {
                id: 1,
                name: "test".into(),
                search: pattern(text),
            };
            assert!(!validate(&[e]).unwrap_err().to_string().contains("private"));
        }
        for name in [" ", "a\rb", &"x".repeat(81)] {
            assert!(check_name(&[], None, name).is_err());
        }
        let entries: Vec<_> = (0..=LIMIT)
            .map(|i| Entry {
                id: i as u64,
                name: format!("pattern {i}"),
                search: pattern("  "),
            })
            .collect();
        assert!(validate(&entries[..LIMIT]).is_ok());
        assert!(check_name(&entries[..LIMIT], Some(0), "updated").is_ok());
        assert!(check_name(&entries[..LIMIT], None, "new").is_err());
        assert!(validate(&entries).is_err());
    }
}
