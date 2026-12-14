//! Named, opt-in copies of completed analysis. No draft, credential, approval,
//! connection identifier or provider routing setting is part of this format.
use super::{Attachment, MAX_INPUT, Reply, Task, read_small};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    io::Write,
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;

const MAGIC: &[u8] = b"W11TERM-ANALYSES-1\n";
const LIMIT: usize = 32;
const MAX_BYTES: usize = 8 * 1024 * 1024;

#[derive(Deserialize, Serialize)]
pub struct Exchange {
    pub question: String,
    pub attachment: Option<Attachment>,
    pub reply: Reply,
}

#[derive(Deserialize, Serialize)]
pub struct Transcript {
    pub task: Task,
    pub evidence: String,
    pub turns: Vec<Exchange>,
}

#[derive(Deserialize, Serialize)]
pub struct Entry {
    pub id: u64,
    pub title: String,
    pub saved_at: i64,
    pub transcript: Transcript,
}

fn path() -> Result<PathBuf> {
    Ok(crate::keys::data_dir()?.join("openrouter-analyses.dpapi"))
}

pub fn list() -> Result<Vec<Entry>> {
    load(&path()?)
}

pub fn save(title: String, transcript: Transcript) -> Result<()> {
    insert(&path()?, title, transcript)
}

pub fn remove(id: u64) -> Result<Vec<Entry>> {
    delete(&path()?, id)
}

fn validate(items: &[Entry]) -> Result<()> {
    ensure!(
        items.len() <= LIMIT,
        "You can keep up to {LIMIT} saved analyses. Delete one to save another."
    );
    let mut seen = HashSet::new();
    for entry in items {
        ensure!(seen.insert(entry.id), "Duplicate saved analysis identifier");
        ensure!(
            !entry.title.trim().is_empty()
                && entry.title.chars().count() <= 96
                && !entry.title.chars().any(char::is_control),
            "Choose a single-line name of up to 96 characters"
        );
        let data = &entry.transcript;
        ensure!(
            (1..=13).contains(&data.turns.len())
                && !data.evidence.trim().is_empty()
                && data.evidence.len() <= MAX_INPUT,
            "Incomplete or oversized saved analysis"
        );
        for turn in &data.turns {
            ensure!(
                turn.question.len() <= MAX_INPUT
                    && turn
                        .attachment
                        .as_ref()
                        .is_none_or(|a| a.len() <= MAX_INPUT && !a.trim().is_empty())
                    && !turn.reply.text.trim().is_empty()
                    && turn.reply.text.len() <= 1024 * 1024,
                "Invalid saved analysis turn"
            );
        }
    }
    Ok(())
}

fn load(path: &Path) -> Result<Vec<Entry>> {
    let Some(encrypted) = read_small(path, (MAX_BYTES + 64 * 1024) as u64)
        .context("Could not read the saved analyses file")?
    else {
        return Ok(vec![]);
    };
    let payload = encrypted
        .strip_prefix(MAGIC)
        .context("Unrecognized saved analyses file")?;
    let plain = crate::keys::crypt(payload, false)
        .context("Windows could not unlock saved analyses for this user")?;
    ensure!(
        plain.len() <= MAX_BYTES,
        "Saved analyses exceed the storage limit"
    );
    // Avoid propagating a serde diagnostic that quotes transcript contents.
    let items: Vec<Entry> = serde_json::from_slice(&plain)
        .map_err(|_| anyhow::anyhow!("Could not read saved analyses"))?;
    validate(&items)?;
    Ok(items)
}

fn update(path: &Path, edit: impl FnOnce(&mut Vec<Entry>) -> Result<()>) -> Result<Vec<Entry>> {
    crate::stored_json::locked(path, "saved analyses", |directory| {
        // Re-read under the lock so a second window never replaces newer edits.
        let mut items = load(path)?;
        edit(&mut items)?;
        validate(&items)?;
        let plain = Zeroizing::new(serde_json::to_vec(&items)?);
        ensure!(
            plain.len() <= MAX_BYTES,
            "Saved analyses exceed 8 MiB. Delete an older copy to make space."
        );
        let encrypted = crate::keys::crypt(&plain, true)?;
        let mut file = tempfile::NamedTempFile::new_in(directory)?;
        crate::keys::current_user_acl(file.path())?;
        file.write_all(MAGIC)?;
        file.write_all(&encrypted)?;
        file.as_file().sync_all()?;
        file.persist(path)
            .context("Saving Windows-protected analyses")?;
        Ok(items)
    })
}

fn insert(path: &Path, title: String, transcript: Transcript) -> Result<()> {
    update(path, |items| {
        let title = title.trim().to_owned();
        ensure!(
            !items.iter().any(|e| e.title.eq_ignore_ascii_case(&title)),
            "An analysis with this name already exists. Choose another name."
        );
        items.insert(
            0,
            Entry {
                id: rand::random(),
                title,
                saved_at: chrono::Utc::now().timestamp(),
                transcript,
            },
        );
        Ok(())
    })?;
    Ok(())
}

fn delete(path: &Path, id: u64) -> Result<Vec<Entry>> {
    update(path, |items| {
        let index = items.iter().position(|e| e.id == id).context(
            "That saved analysis has already been deleted. Reopen the list to refresh it.",
        )?;
        items.remove(index);
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> Transcript {
        Transcript {
            task: Task::Viewport,
            evidence: "reviewed text α".into(),
            turns: vec![
                Exchange {
                    question: "Why this?".into(),
                    attachment: None,
                    reply: Reply {
                        truncated: false,
                        text: "**First reply**".into(),
                        model: Some("test/model".into()),
                        usage: None,
                    },
                },
                Exchange {
                    question: "Now?".into(),
                    attachment: Some(Attachment::Command("evidence [redacted]".into())),
                    reply: Reply {
                        truncated: true,
                        text: "Second reply".into(),
                        model: None,
                        usage: None,
                    },
                },
            ],
        }
    }

    #[test]
    fn old_command_strings_and_new_pane_snapshots_keep_their_sources() -> Result<()> {
        let mut data = serde_json::to_value(sample())?;
        assert_eq!(data["turns"][1]["attachment"], "evidence [redacted]");
        let legacy: Transcript = serde_json::from_value(data.clone())?;
        assert!(matches!(
            legacy.turns[1].attachment,
            Some(Attachment::Command(_))
        ));
        data["turns"][1]["attachment"] = serde_json::json!({"viewport":"rows\nstill changing"});
        let restored: Transcript = serde_json::from_value(data.clone())?;
        let snapshot = restored.turns[1].attachment.as_ref().unwrap();
        assert_eq!(snapshot.label(), "Attached pane snapshot");
        assert_eq!(serde_json::to_value(restored)?, data);
        data["turns"][1]["attachment"] = serde_json::json!({"web_chat": "Assistant\nprior check"});
        let restored: Transcript = serde_json::from_value(data.clone())?;
        let chat = restored.turns[1].attachment.as_ref().unwrap();
        assert_eq!(chat.label(), "Attached Open WebUI excerpt");
        assert_eq!(serde_json::to_value(restored)?, data);
        data["turns"][1]["attachment"] = serde_json::json!({"recent_reply": "Earlier model reply"});
        let restored: Transcript = serde_json::from_value(data.clone())?;
        let quote = restored.turns[1].attachment.as_ref().unwrap();
        assert_eq!(quote.label(), "Attached recent reply");
        assert_eq!(serde_json::to_value(restored)?, data);
        data["turns"][1]["attachment"] =
            serde_json::json!({"triage_sample": "vmstat stdout excerpt\n1: 42"});
        let restored: Transcript = serde_json::from_value(data.clone())?;
        assert_eq!(
            restored.turns[1].attachment.as_ref().unwrap().label(),
            "Attached triage sample"
        );
        assert_eq!(serde_json::to_value(restored)?, data);
        for part in ["input", "attachment", "reply"] {
            data["turns"][1]["attachment"] =
                serde_json::json!({"saved": part, "excerpt": "earlier"});
            let restored: Transcript = serde_json::from_value(data.clone())?;
            assert_eq!(serde_json::to_value(restored)?, data);
        }
        Ok(())
    }

    #[test]
    fn protected_copies_preserve_turns_without_plaintext_and_detect_stale_deletes() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("test.dpapi");
        assert!(load(&path)?.is_empty());
        insert(&path, "Storage investigation".into(), sample())?;
        let original = std::fs::read(&path)?;
        assert!(original.starts_with(MAGIC));
        for secret in [
            "Storage investigation",
            "reviewed text",
            "First reply",
            "evidence [redacted]",
        ] {
            assert!(
                !original
                    .windows(secret.len())
                    .any(|w| w == secret.as_bytes())
            );
        }
        assert!(insert(&path, "storage investigation".into(), sample()).is_err());
        assert_eq!(std::fs::read(&path)?, original);
        let first = load(&path)?.remove(0);
        assert_eq!(
            first.transcript.turns[1].attachment.as_deref(),
            Some("evidence [redacted]")
        );
        assert!(first.transcript.turns[1].reply.truncated);
        insert(&path, "Another window".into(), sample())?;
        delete(&path, first.id)?;
        insert(&path, "Storage investigation".into(), sample())?;
        assert!(delete(&path, first.id).is_err());
        let entries = load(&path)?;
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[1].title, "Another window");
        Ok(())
    }

    #[test]
    fn damaged_or_locked_library_is_never_overwritten() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("test.dpapi");
        insert(&path, "First".into(), sample())?;
        let mut contents = std::fs::read(&path)?;
        let lock = std::fs::File::open(path.with_extension("lock"))?;
        lock.try_lock()?;
        assert!(insert(&path, "Busy".into(), sample()).is_err());
        drop(lock);
        assert_eq!(std::fs::read(&path)?, contents);
        contents.truncate(contents.len() / 2);
        std::fs::write(&path, &contents)?;
        assert!(insert(&path, "Second".into(), sample()).is_err());
        assert_eq!(std::fs::read(&path)?, contents);
        Ok(())
    }

    #[test]
    fn rejects_empty_turns_and_oversized_input() {
        let mut entry = Entry {
            id: 1,
            title: "t".into(),
            saved_at: 0,
            transcript: sample(),
        };
        entry.transcript.evidence = "x".repeat(MAX_INPUT + 1);
        assert!(validate(std::slice::from_ref(&entry)).is_err());
        entry.transcript.evidence = "ok".into();
        entry.transcript.turns.clear();
        assert!(validate(&[entry]).is_err());
    }
}
