//! Named, opt-in copies of completed analysis. No draft, credential, approval,
//! connection identifier or provider routing setting is part of this format.
use super::{Attachment, HARD_INPUT, Reply, Task, protected::Store};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

const MAGIC: &[u8] = b"W11TERM-ANALYSES-1\n";
const LIMIT: usize = 32;
const STORE: Store<Entry> = Store {
    label: "saved analyses",
    magic: MAGIC,
    max_bytes: 8 * 1024 * 1024,
    validate,
};

#[derive(Deserialize, Serialize, PartialEq, Eq)]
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

/// A handle to a particular revision of a local copy. Never serialized.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Origin {
    id: u64,
    replies: usize,
}

impl Entry {
    pub fn origin(&self) -> Origin {
        Origin {
            id: self.id,
            replies: self.transcript.turns.len(),
        }
    }
}

impl Origin {
    pub fn key(self) -> u64 {
        self.id
    }

    pub fn has_more(self, replies: usize) -> bool {
        self.replies < replies
    }

    pub fn review(self, transcript: Transcript) -> Result<Continuation> {
        self.prepare(&path()?, transcript)
    }

    fn prepare(self, path: &Path, transcript: Transcript) -> Result<Continuation> {
        let items = load(path)?;
        let index = self.check(&items, &transcript)?;
        Ok(Continuation {
            original: self,
            title: items[index].title.clone(),
            transcript,
        })
    }

    fn check(self, items: &[Entry], data: &Transcript) -> Result<usize> {
        let index = items.iter().position(|entry| entry.origin() == self)
            .context("The saved copy changed or was deleted. Save under a new name or reopen the latest copy.")?;
        let stored = &items[index].transcript;
        ensure!(
            self.has_more(data.turns.len())
                && data.task == stored.task
                && data.evidence == stored.evidence
                && data.turns.starts_with(&stored.turns),
            "This conversation differs from the saved copy. Choose a new name to keep both."
        );
        Ok(index)
    }
}

/// The exact completed conversation shown for local update. Check the prefix
/// again under the file lock when the operator approves it.
pub struct Continuation {
    original: Origin,
    title: String,
    transcript: Transcript,
}

impl Continuation {
    pub fn title(&self) -> &str {
        &self.title
    }
    pub fn additional_replies(&self) -> usize {
        self.transcript.turns.len() - self.original.replies
    }

    pub fn commit(self) -> Result<Origin> {
        self.apply(&path()?)
    }

    fn apply(self, path: &Path) -> Result<Origin> {
        let items = update(path, |items| {
            let index = self.original.check(items, &self.transcript)?;
            ensure!(
                items[index].title == self.title,
                "The saved name changed. Reopen the latest copy."
            );
            let mut entry = items.remove(index);
            // Rotate the revision so a stale delete or second update cannot
            // operate on a version the other window has never seen.
            entry.id = rand::random();
            entry.transcript = self.transcript;
            entry.saved_at = chrono::Utc::now().timestamp();
            items.insert(0, entry);
            Ok(())
        })?;
        Ok(items[0].origin())
    }
}

fn path() -> Result<PathBuf> {
    Ok(crate::keys::data_dir()?.join("openrouter-analyses.dpapi"))
}

pub fn list() -> Result<Vec<Entry>> {
    load(&path()?)
}

pub fn save(title: String, transcript: Transcript) -> Result<()> {
    save_with_origin(title, transcript).map(drop)
}

pub fn save_with_origin(title: String, transcript: Transcript) -> Result<Origin> {
    insert(&path()?, title, transcript)
}

pub fn remove(id: u64) -> Result<Vec<Entry>> {
    delete(&path()?, id)
}

/// Rename only the exact version the user previewed. Rotating the revision
/// also invalidates any outstanding confirmation from another window.
pub fn rename(expected: Origin, title: String) -> Result<(Vec<Entry>, Origin)> {
    rename_at(&path()?, expected, title)
}

fn rename_at(path: &Path, expected: Origin, title: String) -> Result<(Vec<Entry>, Origin)> {
    let title = title.trim();
    let next = Origin {
        id: rand::random(),
        ..expected
    };
    let items = update(path, |items| {
        let index = items
            .iter()
            .position(|item| item.origin() == expected)
            .context("This analysis changed or was deleted. Reopen the list to refresh it.")?;
        check_name(items, Some(expected), title)?;
        items[index].title = title.to_owned();
        items[index].id = next.id;
        Ok(())
    })?;
    Ok((items, next))
}

/// Report name conflicts while editing and repeat the check under the lock.
pub fn check_name(items: &[Entry], expected: Option<Origin>, title: &str) -> Result<()> {
    let title = title.trim();
    validate_title(title)?;
    for item in items {
        if Some(item.origin()) == expected {
            ensure!(item.title != title, "Enter a different name.");
        } else {
            ensure!(
                !item.title.eq_ignore_ascii_case(title),
                "An analysis with this name already exists. Choose another name."
            );
        }
    }
    Ok(())
}

fn validate_title(title: &str) -> Result<()> {
    ensure!(
        !title.trim().is_empty()
            && title.chars().count() <= 96
            && !title.chars().any(char::is_control),
        "Choose a single-line name of up to 96 characters"
    );
    Ok(())
}

fn validate(items: &[Entry]) -> Result<()> {
    ensure!(
        items.len() <= LIMIT,
        "You can keep up to {LIMIT} saved analyses. Delete one to save another."
    );
    let mut seen = HashSet::new();
    for entry in items {
        ensure!(seen.insert(entry.id), "Duplicate saved analysis identifier");
        validate_title(&entry.title)?;
        let data = &entry.transcript;
        // An explicit higher review limit belongs to the original request.
        // Its completed fields must still reopen when the default is smaller.
        ensure!(
            (1..=13).contains(&data.turns.len())
                && !data.evidence.trim().is_empty()
                && data.evidence.len() <= HARD_INPUT,
            "Incomplete or oversized saved analysis"
        );
        for turn in &data.turns {
            ensure!(
                turn.question.len() <= HARD_INPUT
                    && turn
                        .attachment
                        .as_ref()
                        .is_none_or(|a| a.len() <= HARD_INPUT && !a.trim().is_empty())
                    && !turn.reply.text.trim().is_empty()
                    && turn
                        .reply
                        .model
                        .as_deref()
                        .is_none_or(super::webui::Upload::includes_model)
                    && turn.reply.text.len() <= 1024 * 1024,
                "Invalid saved analysis turn"
            );
        }
    }
    Ok(())
}

fn load(path: &Path) -> Result<Vec<Entry>> {
    STORE.load(path)
}

fn update(path: &Path, edit: impl FnOnce(&mut Vec<Entry>) -> Result<()>) -> Result<Vec<Entry>> {
    STORE.update(path, edit)
}

fn insert(path: &Path, title: String, transcript: Transcript) -> Result<Origin> {
    let items = update(path, |items| {
        let title = title.trim().to_owned();
        check_name(items, None, &title)?;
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
    Ok(items[0].origin())
}

fn delete(path: &Path, id: u64) -> Result<Vec<Entry>> {
    update(path, |items| {
        let index = items
            .iter()
            .position(|e| e.id == id)
            .context("This analysis changed or was deleted. Reopen the list to refresh it.")?;
        items.remove(index);
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn renaming_keeps_the_transcript_and_timestamp_and_retires_the_old_revision() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("rename.dpapi");
        let original = insert(&file, "Original".into(), sample())?;
        let stale = original.prepare(&file, continued())?;
        let other = insert(&file, "Other".into(), sample())?;
        let before = std::fs::read(&file)?;
        for name in [" ", "Original", "OTHER ", "two\nlines", &"a".repeat(97)] {
            assert!(rename_at(&file, original, name.into()).is_err());
            assert_eq!(std::fs::read(&file)?, before);
        }
        let timestamp = load(&file)?[1].saved_at;
        let (items, current) = rename_at(&file, original, "  ORIGINAL  ".into())?;
        assert_eq!(items[0].origin(), other);
        assert_eq!(items[1].title, "ORIGINAL");
        assert_eq!(items[1].saved_at, timestamp);
        assert_eq!(items[1].origin(), current);
        assert_eq!(
            serde_json::to_value(&items[1].transcript)?,
            serde_json::to_value(sample())?
        );
        assert!(rename_at(&file, original, "Old".into()).is_err());
        assert!(stale.apply(&file).is_err());
        assert!(delete(&file, original.id).is_err());
        current.prepare(&file, continued())?.apply(&file)?;
        assert_eq!(load(&file)?[0].title, "ORIGINAL");
        Ok(())
    }

    fn continued() -> Transcript {
        let mut data = sample();
        data.turns.push(Exchange {
            question: "one more".into(),
            attachment: None,
            reply: Reply {
                text: "new private answer".into(),
                model: Some("m".into()),
                truncated: false,
                usage: None,
            },
        });
        data
    }

    #[test]
    fn saved_estimates_keep_the_original_parts_and_leave_older_totals_alone() -> Result<()> {
        use crate::openrouter::{Usage, ledger::Provider, parse_reply};
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("estimate.dpapi");
        let mut data = sample();
        let wire = br#"{
            "model":"gpt-5-mini",
            "choices":[{"message":{"content":"fixture"}}],
            "usage":{"prompt_tokens":1000,"completion_tokens":10,
                     "prompt_tokens_details":{"cached_tokens":400}}
        }"#;
        data.turns[0].reply = parse_reply(wire, Provider::OpenAI)?;
        data.turns[1].reply.usage = Some(Usage {
            provider: Some(Provider::OpenAI),
            cost_usd_nanos: Some(123),
            ..Default::default()
        });
        insert(&path, "Saved estimates".into(), data)?;
        let entries = load(&path)?;
        let turns = &entries[0].transcript.turns;
        let usage = turns[0].reply.usage.as_ref().unwrap();
        assert_eq!(usage.cost_usd_nanos, Some(180_000));
        let parts = usage.estimate_breakdown().unwrap();
        assert_eq!(parts.cache_savings(), Some(90_000));
        assert_eq!(
            (parts.input, parts.cache_read, parts.output),
            (150_000, 10_000, 20_000)
        );
        let old = turns[1].reply.usage.as_ref().unwrap();
        assert_eq!(old.cost_usd_nanos, Some(123));
        assert!(old.estimate_breakdown().is_none());
        Ok(())
    }

    #[test]
    fn update_appends_only_to_an_unchanged_prefix_and_invalidates_stale_deletes() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("append.dpapi");
        let first = insert(&path, "Original".into(), sample())?;
        assert!(first.prepare(&path, sample()).is_err());
        for alter in [
            (|data: &mut Transcript| data.evidence.push('!')) as fn(&mut Transcript),
            |data| data.turns[0].question.push('!'),
            |data| data.turns[0].reply.text.push('!'),
            |data| data.turns[1].attachment = None,
            |data| data.turns.swap(0, 1),
        ] {
            let mut branch = continued();
            alter(&mut branch);
            assert!(first.prepare(&path, branch).is_err());
        }
        let reviewed = first.prepare(&path, continued())?;
        let stale = first.prepare(&path, continued())?;
        assert_eq!(reviewed.title(), "Original");
        assert_eq!(reviewed.additional_replies(), 1);
        insert(&path, "Concurrent".into(), sample())?;
        let new = reviewed.apply(&path)?;
        assert_ne!(new.id, first.id);
        assert_eq!(new.replies, 3);
        let bytes = std::fs::read(&path)?;
        assert!(!bytes.windows(18).any(|s| s == b"new private answer"));
        assert!(stale.apply(&path).is_err());
        assert!(delete(&path, first.id).is_err());
        assert_eq!(std::fs::read(&path)?, bytes);
        let items = load(&path)?;
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].title, "Original");
        assert_eq!(items[0].origin(), new);
        assert_eq!(
            items[0].transcript.turns[2].reply.text,
            "new private answer"
        );
        assert_eq!(items[1].title, "Concurrent");
        Ok(())
    }

    #[test]
    fn an_update_works_at_capacity_and_never_recreates_a_removed_entry() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("full.dpapi");
        let first = insert(&path, "Original".into(), sample())?;
        let plan = first.prepare(&path, continued())?;
        update(&path, |items| {
            for id in 1..LIMIT {
                items.push(Entry {
                    id: first.id.wrapping_add(id as u64),
                    title: format!("Item {id}"),
                    saved_at: 0,
                    transcript: sample(),
                });
            }
            Ok(())
        })?;
        let next = plan.apply(&path)?;
        assert_eq!(load(&path)?.len(), LIMIT);
        let mut data = continued();
        data.turns.push(sample().turns.remove(0));
        let stale = next.prepare(&path, data)?;
        delete(&path, next.id)?;
        insert(&path, "Original".into(), sample())?;
        assert!(stale.apply(&path).is_err());
        assert_eq!(load(&path)?[0].transcript.turns.len(), 2);
        Ok(())
    }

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
    fn reject_invalid_model_metadata_on_save_and_salvage_legacy_answers_on_load() {
        let mut entry = Entry {
            id: 1,
            title: "t".into(),
            saved_at: 0,
            transcript: sample(),
        };
        for label in ["é".repeat(129), "untrusted\rlabel".into(), String::new()] {
            entry.transcript.turns[0].reply.model = Some(label);
            assert!(validate(std::slice::from_ref(&entry)).is_err());
            let restored: Entry =
                serde_json::from_value(serde_json::to_value(&entry).unwrap()).unwrap();
            let reply = &restored.transcript.turns[0].reply;
            assert_eq!(reply.text, "**First reply**");
            assert!(reply.model.is_none());
            assert!(validate(&[restored]).is_ok());
        }
    }

    #[test]
    fn protected_history_preserves_large_approved_fields_within_hard_limits() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("large.dpapi");
        let mut transcript = sample();
        transcript.evidence = "é".repeat(HARD_INPUT / 2);
        transcript.turns[0].question = "q".repeat(HARD_INPUT);
        transcript.turns[1].attachment = Some(Attachment::Scratchpad {
            scratchpad: "x".repeat(HARD_INPUT),
        });
        insert(&path, "Large review".into(), transcript)?;
        let mut entry = load(&path)?.remove(0);
        assert_eq!(entry.transcript.evidence, "é".repeat(HARD_INPUT / 2));
        assert_eq!(entry.transcript.turns[0].question.len(), HARD_INPUT);
        assert_eq!(
            entry.transcript.turns[1].attachment.as_ref().unwrap().len(),
            HARD_INPUT
        );
        entry.transcript.turns[0].question.push('!');
        assert!(validate(std::slice::from_ref(&entry)).is_err());
        entry.transcript.turns[0].question.clear();
        entry.transcript.turns[1]
            .attachment
            .as_mut()
            .unwrap()
            .text_mut()
            .push('!');
        assert!(validate(&[entry]).is_err());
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
        entry.transcript.evidence = "x".repeat(HARD_INPUT + 1);
        assert!(validate(std::slice::from_ref(&entry)).is_err());
        entry.transcript.evidence = "ok".into();
        entry.transcript.turns.clear();
        assert!(validate(&[entry]).is_err());
    }
}
