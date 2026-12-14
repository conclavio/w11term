//! Compare an explicit read of a chat with the path we just exported. Keep
//! fingerprints, never a second copy of the original messages in the UI.
use super::{Chat, Response, branches};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use sha2::{Digest, Sha256};

pub enum Updates {
    Unchanged,
    Generating,
    Added(Chat, ReadPosition),
}

/// Fingerprints of the readable messages after the verified export. A
/// different branch, even with identical wording, is never silently skipped.
#[derive(Clone, PartialEq, Eq)]
pub struct ReadPosition(std::sync::Arc<[[u8; 32]]>);

impl ReadPosition {
    pub fn matching_prefix(&self, read: &Self) -> Option<usize> {
        self.0.starts_with(&read.0).then_some(read.0.len())
    }
}

#[derive(Default)]
pub(super) struct Baseline(Vec<[u8; 32]>);

pub(super) fn stamp(id: &str, user: bool, text: &str) -> [u8; 32] {
    Sha256::new()
        .chain_update((id.len() as u64).to_le_bytes())
        .chain_update(id.as_bytes())
        .chain_update([u8::from(user)])
        .chain_update(text.as_bytes())
        .finalize()
        .into()
}

const DIFFERENT: &str = "The active branch no longer matches the export. Use Open WebUI history to review the full chat.";
const INVALID: &str = "Open WebUI returned an incomplete or invalid chat.";

impl Baseline {
    pub(super) fn record(&mut self, id: &str, user: bool, text: &str) {
        self.0.push(stamp(id, user, text));
    }

    pub(super) fn since(&self, id: &str, body: &[u8]) -> Result<Updates> {
        let response: Response =
            serde_json::from_slice(body).map_err(|_| anyhow::anyhow!(INVALID))?;
        ensure!(response.id == id, INVALID);
        if response.generating()? {
            return Ok(Updates::Generating);
        }
        // Follow parents from currentId only. Bound the walk before expanding
        // any text so cycles cannot inflate the returned transcript.
        let history = response.chat.history;
        let mut path = Vec::new();
        let mut current = history.current_id.as_str();
        loop {
            ensure!(
                path.len() < branches::MAX_MESSAGES,
                "The active chat exceeds 512 messages or contains a cycle."
            );
            let node = history.messages.get(current).context(INVALID)?;
            ensure!(
                !current.is_empty() && node["id"].as_str() == Some(current),
                INVALID
            );
            path.push((current, node));
            match node.get("parentId") {
                Some(Value::Null) => break,
                Some(Value::String(parent)) => current = parent,
                _ => anyhow::bail!(INVALID),
            }
        }
        ensure!(!self.0.is_empty() && path.len() >= self.0.len(), DIFFERENT);
        let mut total = 0;
        let mut messages = Vec::new();
        let mut stamps = Vec::new();
        let mut omitted = false;
        for (i, (key, node)) in path.into_iter().rev().enumerate() {
            let (message, skipped) = branches::readable(node);
            total += message.as_ref().map_or(0, |message| message.text.len());
            ensure!(
                total <= branches::MAX_BYTES,
                "The active chat exceeds 512 KiB of text."
            );
            if let Some(expected) = self.0.get(i) {
                let message = message.context(DIFFERENT)?;
                ensure!(
                    !skipped && stamp(key, message.user, &message.text) == *expected,
                    DIFFERENT
                );
                continue;
            }
            if node["role"] == "assistant" && node["done"] == false {
                return Ok(Updates::Generating);
            }
            omitted |= skipped;
            if let Some(message) = message {
                stamps.push(stamp(key, message.user, &message.text));
                messages.push(message);
            }
        }
        Ok(if messages.is_empty() {
            Updates::Unchanged
        } else {
            Updates::Added(Chat { messages, omitted }, ReadPosition(stamps.into()))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn read(active: &str, nodes: Value, runs: Value) -> Result<Updates> {
        let mut baseline = Baseline::default();
        baseline.record("u", true, "old input");
        baseline.record("a", false, "old answer");
        let chat = json!({"id":"export","run_ids":runs,"chat":{"history":{
            "currentId":active, "messages":nodes
        }}});
        baseline.since("export", &serde_json::to_vec(&chat)?)
    }

    fn nodes() -> Value {
        json!({
            "u":{"id":"u","parentId":null,"role":"user","content":"old input"},
            "a":{"id":"a","parentId":"u","role":"assistant","content":"old answer"},
            "new":{"id":"new","parentId":"a","role":"user","content":"new question"},
            "tool":{"id":"tool","parentId":"new","role":"tool","content":"private"},
            "b":{"id":"b","parentId":"tool","role":"assistant","content":[
                {"type":"text","text":"new answer"},{"type":"image_url","url":"do not fetch"}
            ]},
            "unused":{"id":"unused","parentId":"new","role":"assistant","content":"other answer"}
        })
    }

    #[test]
    fn only_completed_active_descendants_are_returned() -> Result<()> {
        assert!(matches!(read("a", nodes(), json!([]))?, Updates::Unchanged));
        assert!(matches!(
            read("b", nodes(), json!(["run"]))?,
            Updates::Generating
        ));
        let mut partial = nodes();
        partial["b"]["done"] = json!(false);
        assert!(matches!(
            read("b", partial, json!(null))?,
            Updates::Generating
        ));
        let Updates::Added(chat, _) = read("b", nodes(), json!([]))? else {
            panic!("missing replies")
        };
        assert!(chat.omitted);
        assert_eq!(chat.messages.len(), 2);
        assert!(chat.messages[0].user && chat.messages[0].text == "new question");
        assert!(!chat.messages[1].user && chat.messages[1].text == "new answer");
        Ok(())
    }

    #[test]
    fn read_position_follows_only_the_same_completed_reply_prefix() -> Result<()> {
        let position = |id, data| {
            let Updates::Added(_, marker) = read(id, data, json!([])).unwrap() else {
                panic!("expected a readable reply")
            };
            marker
        };
        let first = position("new", nodes());
        let both = position("b", nodes());
        assert_eq!(both.matching_prefix(&first), Some(1));
        assert_eq!(both.matching_prefix(&both), Some(2));
        assert_eq!(first.matching_prefix(&both), None);
        for (key, value) in [("role", "assistant"), ("content", "edited")] {
            let mut other = nodes();
            other["new"][key] = json!(value);
            assert_eq!(position("b", other).matching_prefix(&first), None);
        }
        let mut second_branch = nodes();
        second_branch["unused"]["content"] = json!("new answer");
        assert_eq!(
            position("unused", second_branch).matching_prefix(&both),
            None
        );
        Ok(())
    }

    #[test]
    fn rewritten_or_broken_history_never_looks_like_a_new_reply() {
        for (id, key, value) in [
            ("u", "content", "edited"),
            ("a", "role", "user"),
            ("new", "parentId", "u"),
            ("a", "id", "another"),
            ("b", "parentId", "missing"),
            ("new", "parentId", "b"),
        ] {
            let mut data = nodes();
            data[id][key] = json!(value);
            assert!(read("b", data, json!([])).is_err());
        }
        let mut data = nodes();
        data["b"]["content"] = json!("x".repeat(branches::MAX_BYTES));
        assert!(read("b", data, json!([])).is_err());
        assert!(read("u", nodes(), json!([])).is_err());
        let mut baseline = Baseline::default();
        baseline.record("a", false, "old answer");
        let wrong = json!({"id":"other","chat":{"history":{"currentId":"a","messages":nodes()}}});
        assert!(
            baseline
                .since("export", &serde_json::to_vec(&wrong).unwrap())
                .is_err()
        );
    }
}
