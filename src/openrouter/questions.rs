//! Explicitly pinned question text. No transcript, model, connection or draft history.
use super::{MAX_INPUT, protected::Store};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const LIMIT: usize = 32;
const STORE: Store<Pin> = Store {
    label: "pinned questions",
    magic: b"W11TERM-QUESTIONS-1\n",
    max_bytes: 1024 * 1024,
    validate,
};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Pin {
    pub id: u64,
    pub name: String,
    pub text: String,
}

fn path() -> Result<PathBuf> {
    Ok(crate::keys::data_dir()?.join("analysis-questions.dpapi"))
}

pub fn list() -> Result<Vec<Pin>> {
    STORE.load(&path()?)
}

fn validate(pins: &[Pin]) -> Result<()> {
    for (index, pin) in pins.iter().enumerate() {
        let earlier = &pins[..index];
        ensure!(
            !earlier.iter().any(|other| other.id == pin.id),
            "Duplicate pinned question ID"
        );
        check(earlier, None, &pin.name, &pin.text)?;
    }
    Ok(())
}

pub fn check(pins: &[Pin], original: Option<u64>, name: &str, text: &str) -> Result<()> {
    let name = name.trim();
    ensure!(
        !name.is_empty() && name.chars().count() <= 96 && !name.chars().any(char::is_control),
        "Enter a single-line name of up to 96 characters."
    );
    ensure!(
        !text.trim().is_empty() && text.len() <= MAX_INPUT && !text.contains('\0'),
        "Enter a question of up to 256 KiB."
    );
    ensure!(
        original.is_some() || pins.len() < LIMIT,
        "Remove a pinned question first. You can keep up to {LIMIT}."
    );
    for pin in pins {
        if Some(pin.id) == original {
            ensure!(
                name != pin.name || text != pin.text,
                "Change the name or question to save."
            );
        } else {
            ensure!(
                !pin.name.eq_ignore_ascii_case(name),
                "Choose a different name. This name is already pinned."
            );
            ensure!(pin.text != text, "This question is already pinned.");
        }
    }
    Ok(())
}

pub enum Change {
    Save {
        original: Option<u64>,
        name: String,
        text: String,
    },
    Remove(u64),
}

impl Change {
    pub fn apply(self) -> Result<Vec<Pin>> {
        self.apply_at(&path()?)
    }

    fn apply_at(self, path: &Path) -> Result<Vec<Pin>> {
        STORE.update(path, |pins| {
            let index = |id| {
                pins.iter().position(|pin| pin.id == id).context(
                    "This pin changed or was removed. Reopen the question picker to refresh it.",
                )
            };
            match self {
                Self::Save {
                    original,
                    name,
                    text,
                } => {
                    let previous = original.map(index).transpose()?;
                    let text = text.replace("\r\n", "\n").replace('\r', "\n");
                    check(pins, original, &name, &text)?;
                    // A fresh ID invalidates editors that still hold the old text.
                    let pin = Pin {
                        id: rand::random(),
                        name: name.trim().into(),
                        text,
                    };
                    if let Some(previous) = previous {
                        pins.remove(previous);
                    }
                    pins.insert(0, pin);
                }
                Self::Remove(id) => {
                    pins.remove(index(id)?);
                }
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pin(original: Option<u64>, name: &str, text: &str) -> Change {
        Change::Save {
            original,
            name: name.into(),
            text: text.into(),
        }
    }

    #[test]
    fn private_questions_round_trip_without_stale_edits_or_deletes() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("questions.dpapi");
        let first =
            pin(None, " Private CPU ", "What happened?\r\nList causes.").apply_at(&file)?[0].id;
        let bytes = std::fs::read(&file)?;
        for private in ["Private CPU", "What happened?"] {
            assert!(
                !bytes
                    .windows(private.len())
                    .any(|chunk| chunk == private.as_bytes())
            );
        }
        let restored = STORE.load(&file)?;
        assert_eq!(restored[0].text, "What happened?\nList causes.");
        assert_eq!(restored[0].name, "Private CPU");
        assert!(pin(None, "private cpu", "other").apply_at(&file).is_err());
        assert!(
            pin(None, "different", "What happened?\rList causes.")
                .apply_at(&file)
                .is_err()
        );
        assert_eq!(std::fs::read(&file)?, bytes);
        pin(None, "Other", "second").apply_at(&file)?;
        let new = pin(Some(first), "Updated", "next").apply_at(&file)?[0].id;
        assert!(pin(Some(first), "old", "stale").apply_at(&file).is_err());
        assert!(Change::Remove(first).apply_at(&file).is_err());
        let left = Change::Remove(new).apply_at(&file)?;
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].name, "Other");
        assert!(pin(Some(new), "revive", "deleted").apply_at(&file).is_err());
        Ok(())
    }

    #[test]
    fn checks_limits_and_keeps_a_damaged_store_intact() -> Result<()> {
        let mut pins = Vec::new();
        for i in 0..LIMIT {
            pins.push(Pin {
                id: i as u64,
                name: i.to_string(),
                text: format!("q{i}"),
            });
        }
        validate(&pins)?;
        assert!(check(&pins, None, "another", "new").is_err());
        check(&pins, Some(0), "replacement", "prompt")?;
        assert!(check(&[], None, "name", &"a".repeat(MAX_INPUT + 1)).is_err());
        assert!(check(&[], None, "one\ntwo", "prompt").is_err());
        assert!(check(&[], None, "name", " \t").is_err());
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("damaged.dpapi");
        std::fs::write(&file, b"keep this file")?;
        assert!(
            pin(None, "label", "sensitive text")
                .apply_at(&file)
                .is_err()
        );
        assert_eq!(std::fs::read(&file)?, b"keep this file");
        Ok(())
    }
}
