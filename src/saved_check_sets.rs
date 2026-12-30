//! Named, local copies of scratchpad checks. Never persist a destination or result.
use crate::{session::ClipboardPaste, ssh::ReviewedCheck};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

const MAX_SETS: usize = 64;
const MAX_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckSet {
    pub name: String,
    pub commands: Vec<String>,
}

impl CheckSet {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            ClipboardPaste::reviewable_line(&self.name) && self.name.trim().chars().count() <= 80,
            "Enter a visible, single-line name of 1–80 characters."
        );
        ensure!(
            (1..=ReviewedCheck::MAX_GROUP).contains(&self.commands.len()),
            "A set needs one to three checks."
        );
        for (i, line) in self.commands.iter().enumerate() {
            ReviewedCheck::validate(line).with_context(|| format!("Check {}", i + 1))?;
            ensure!(
                !self.commands[..i].contains(line),
                "Check {} duplicates an earlier check.",
                i + 1
            );
        }
        Ok(())
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(try_from = "Vec<CheckSet>")]
pub struct Library(Vec<CheckSet>);

impl TryFrom<Vec<CheckSet>> for Library {
    type Error = anyhow::Error;

    fn try_from(sets: Vec<CheckSet>) -> Result<Self> {
        let mut library = Self::default();
        for set in sets {
            library.insert(set)?;
        }
        Ok(library)
    }
}

impl Library {
    pub fn path() -> Result<PathBuf> {
        Ok(crate::keys::data_dir()?.join("saved-check-sets.json"))
    }

    pub fn entries(&self) -> &[CheckSet] {
        &self.0
    }

    pub fn load(path: &Path) -> Result<Self> {
        let file = match File::open(path) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e).context("Opening saved check sets"),
        };
        let mut bytes = Vec::new();
        file.take(MAX_BYTES + 1)
            .read_to_end(&mut bytes)
            .context("Reading saved check sets")?;
        ensure!(
            bytes.len() as u64 <= MAX_BYTES,
            "The saved check sets file exceeds 2 MiB."
        );
        serde_json::from_slice(&bytes).context("Reading saved check sets")
    }

    fn insert(&mut self, mut set: CheckSet) -> Result<()> {
        set.validate()?;
        set.name = set.name.trim().to_owned();
        let name = set.name.to_lowercase();
        let index = self
            .0
            .binary_search_by(|entry| entry.name.to_lowercase().cmp(&name))
            .err()
            .context("That check set name is already in use.")?;
        ensure!(
            self.0.len() < MAX_SETS,
            "You can save up to {MAX_SETS} check sets."
        );
        self.0.insert(index, set);
        Ok(())
    }

    /// Check the full snapshot, including command order, while holding the write lock.
    pub fn update(path: &Path, before: Option<&CheckSet>, after: Option<CheckSet>) -> Result<Self> {
        crate::stored_json::update(path, "check sets", || {
            let mut library = Self::load(path)?;
            ensure!(before.is_some() || after.is_some(), "Choose a check set.");
            if let Some(before) = before {
                let index =
                    library.0.iter().position(|entry| entry == before).context(
                        "This check set changed. Reopen the library and review it again.",
                    )?;
                library.0.remove(index);
            }
            if let Some(after) = after {
                library.insert(after)?;
            }
            Ok(library)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn example() -> CheckSet {
        CheckSet {
            name: "Service".into(),
            commands: vec![
                "journalctl -u {{unit}}".into(),
                "printf 'a'\nprintf 'b'\n".into(),
            ],
        }
    }

    #[test]
    fn snapshots_preserve_order_and_an_old_window_cannot_remove_a_changed_set() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sets.json");
        let first = example();
        Library::update(&path, None, Some(first.clone())).unwrap();
        let mut next = first.clone();
        next.commands.reverse();
        Library::update(&path, Some(&first), Some(next.clone())).unwrap();
        assert!(Library::update(&path, Some(&first), None).is_err());
        assert_eq!(
            Library::load(&path).unwrap().entries(),
            std::slice::from_ref(&next)
        );
        assert!(
            Library::update(&path, Some(&next), None)
                .unwrap()
                .entries()
                .is_empty()
        );
    }

    #[test]
    fn both_load_and_save_validate_every_check_and_never_overwrite_invalid_data() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sets.json");
        for commands in [
            vec![],
            vec!["a", "b", "c", "d"],
            vec!["ok", "ok"],
            vec!["ok", "bad\u{200b}"],
            vec!["ok", "a\rb"],
        ] {
            let invalid = CheckSet {
                commands: commands.into_iter().map(String::from).collect(),
                ..example()
            };
            assert!(serde_json::from_value::<Library>(serde_json::json!([invalid])).is_err());
            assert!(Library::update(&path, None, Some(invalid)).is_err());
        }
        fs::write(&path, b"broken").unwrap();
        assert!(Library::update(&path, None, Some(example())).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"broken");
    }

    #[test]
    fn duplicate_names_are_rejected_without_replacing_the_original() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sets.json");
        Library::update(&path, None, Some(example())).unwrap();
        let mut other = example();
        other.name = " service ".into();
        other.commands.reverse();
        assert!(Library::update(&path, None, Some(other)).is_err());
        assert_eq!(Library::load(&path).unwrap().entries(), &[example()]);
    }
}
