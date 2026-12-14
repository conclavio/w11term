//! A chat is a tree. Index it once on the download worker and materialize
//! only one path at a time. Keep no server IDs, tool payloads or media here.
use super::*;
use serde_json::Value;

pub(super) const MAX_MESSAGES: usize = 512;
pub(super) const MAX_BYTES: usize = 512 * 1024;
const INVALID: &str = "Open WebUI returned an incomplete or invalid chat branch";

struct Node {
    parent: Option<usize>,
    message: Option<Message>,
    omitted: bool,
}

struct Tip {
    node: usize,
    count: usize,
    timestamp: Option<i64>,
}

pub struct Summary<'a> {
    pub messages: usize,
    pub timestamp: Option<i64>,
    pub last: &'a Message,
}

/// The readable active path only. New messages can be appended without
/// reusing checked text from a different path or a rewritten message.
#[derive(Clone)]
pub struct Version {
    stamps: Vec<[u8; 32]>,
    pub generating: bool,
}

impl Version {
    pub fn extends(&self, previous: &Self) -> bool {
        self.stamps.starts_with(&previous.stamps)
    }
}

pub struct Branches {
    version: Version,
    nodes: Vec<Node>,
    tips: Vec<Tip>,
}

pub(super) fn readable(node: &Value) -> (Option<Message>, bool) {
    let user = match node["role"].as_str() {
        Some("user") => true,
        Some("assistant") => false,
        _ => return (None, true),
    };
    let mut omitted = false;
    let text = match &node["content"] {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| {
                if part["type"] == "text"
                    && let Some(s) = part["text"].as_str()
                {
                    Some(s)
                } else {
                    omitted = true;
                    None
                }
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    };
    if text.trim().is_empty() {
        return (None, true);
    }
    (Some(Message { user, text }), omitted)
}

impl Branches {
    pub(super) fn parse(id: &str, bytes: &[u8]) -> Result<Self> {
        let response: Response =
            serde_json::from_slice(bytes).map_err(|_| anyhow::anyhow!(INVALID))?;
        ensure!(response.id == id, INVALID);
        let mut generating = response.generating()?;
        let history = response.chat.history;
        // Parent pointers are authoritative. Visiting only from roots excludes
        // cycles, dangling links and mismatched IDs without recursive descent.
        let mut children = HashMap::<Option<&str>, Vec<&str>>::new();
        for (key, node) in &history.messages {
            if key.is_empty() || node["id"].as_str() != Some(key) {
                continue;
            }
            let parent = match node.get("parentId") {
                Some(Value::Null) => None,
                Some(Value::String(parent)) => Some(parent.as_str()),
                _ => continue,
            };
            children.entry(parent).or_default().push(key);
        }
        let mut nodes = Vec::new();
        let mut keys = Vec::new();
        let mut tips = Vec::new();
        let mut active = None;
        let mut pending = vec![(None, None, 0usize, 0usize, 0usize)];
        while let Some((parent_key, parent, depth, size, count)) = pending.pop() {
            let Some(ids) = children.get(&parent_key) else {
                continue;
            };
            for &key in ids {
                let raw = &history.messages[key];
                let (message, omitted) = readable(raw);
                let size = size + message.as_ref().map_or(0, |m| m.text.len());
                let count = count + usize::from(message.is_some());
                if depth >= MAX_MESSAGES || size > MAX_BYTES {
                    continue;
                }
                let node = nodes.len();
                let leaf = !children.contains_key(&Some(key));
                let tip = Tip {
                    node,
                    count,
                    timestamp: raw["timestamp"].as_i64(),
                };
                if key == history.current_id {
                    ensure!(
                        count > 0,
                        "This chat has no readable user or assistant text"
                    );
                    active = Some(tip);
                } else if leaf && message.is_some() {
                    tips.push((key, tip));
                }
                keys.push(key);
                nodes.push(Node {
                    parent,
                    message,
                    omitted,
                });
                if !leaf {
                    pending.push((Some(key), Some(node), depth + 1, size, count));
                }
            }
        }
        // Never silently fall back to a different answer.
        let active = active.context("Open WebUI active branch is invalid, missing, or exceeds 512 messages or 512 KiB of text")?;
        let mut stamps = Vec::with_capacity(active.count);
        let mut last = Some(active.node);
        while let Some(index) = last {
            let key = keys[index];
            let raw = &history.messages[key];
            generating |= raw["role"] == "assistant" && raw["done"] == false;
            if let Some(message) = &nodes[index].message {
                stamps.push(updates::stamp(key, message.user, &message.text));
            }
            last = nodes[index].parent;
        }
        stamps.reverse();
        let version = Version { stamps, generating };
        tips.sort_unstable_by(|(a, left), (b, right)| {
            right.timestamp.cmp(&left.timestamp).then_with(|| a.cmp(b))
        });
        let tips = std::iter::once(active)
            .chain(tips.into_iter().map(|(_, tip)| tip))
            .collect();
        Ok(Self {
            nodes,
            tips,
            version,
        })
    }

    pub fn version(&self) -> &Version {
        &self.version
    }

    pub fn count(&self) -> usize {
        self.tips.len()
    }

    /// One result per matching path, in chooser order. Parents precede
    /// children, so inspect a shared prompt only once even for many replies.
    pub fn latest_matches<T: Clone>(
        &self,
        mut inspect: impl FnMut(&Message) -> Option<T>,
    ) -> Vec<(usize, T)> {
        let mut latest: Vec<Option<T>> = Vec::with_capacity(self.nodes.len());
        for node in &self.nodes {
            let found = node
                .message
                .as_ref()
                .and_then(&mut inspect)
                .or_else(|| node.parent.and_then(|parent| latest[parent].clone()));
            latest.push(found);
        }
        self.tips
            .iter()
            .enumerate()
            .filter_map(|(index, tip)| Some((index, latest[tip.node].clone()?)))
            .collect()
    }

    pub fn summary(&self, index: usize) -> Option<Summary<'_>> {
        let tip = self.tips.get(index)?;
        let mut node = &self.nodes[tip.node];
        while node.message.is_none() {
            node = &self.nodes[node.parent?];
        }
        Some(Summary {
            messages: tip.count,
            timestamp: tip.timestamp,
            last: node.message.as_ref()?,
        })
    }

    pub fn branch(&self, index: usize) -> Option<Chat> {
        let tip = self.tips.get(index)?;
        let mut next = Some(tip.node);
        let mut messages = Vec::with_capacity(tip.count);
        let mut omitted = false;
        while let Some(pos) = next {
            let node = &self.nodes[pos];
            omitted |= node.omitted;
            if let Some(message) = &node.message {
                messages.push(message.clone());
            }
            next = node.parent;
        }
        messages.reverse();
        Some(Chat { messages, omitted })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn parse(current: &str, messages: Value) -> Result<Branches> {
        let data =
            json!({"id":"chat","chat":{"history":{"currentId": current, "messages": messages}}});
        Branches::parse("chat", &serde_json::to_vec(&data)?)
    }

    #[test]
    fn refresh_matches_only_unchanged_message_ids_roles_and_text() -> Result<()> {
        let original = json!({
            "u":{"id":"u","parentId":null,"role":"user","content":"question"},
            "a":{"id":"a","parentId":"u","role":"assistant","content":"answer"},
            "b":{"id":"b","parentId":"u","role":"assistant","content":"answer"},
            "c":{"id":"c","parentId":"a","role":"user","content":"next"}
        });
        let old = parse("a", original.clone())?;
        let version = old.version();
        assert!(!version.generating);
        assert!(parse("c", original.clone())?.version().extends(version));
        assert!(!parse("u", original.clone())?.version().extends(version));
        assert!(!parse("b", original.clone())?.version().extends(version));
        for (field, changed) in [("role", "assistant"), ("content", "edited")] {
            let mut edited = original.clone();
            edited["u"][field] = json!(changed);
            assert!(!parse("c", edited)?.version().extends(version));
        }
        let mut partial = original;
        partial["b"]["done"] = json!(false);
        assert!(!parse("a", partial.clone())?.version().generating);
        assert!(parse("b", partial)?.version().generating);
        Ok(())
    }

    #[test]
    fn alternatives_follow_their_own_parents_and_omit_non_message_content() {
        let branches = parse("b", json!({
            "u":{"id":"u","parentId":null,"childrenIds":["bogus"],"role":"user","content":"original"},
            "a":{"id":"a","parentId":"u","role":"assistant","content":"prior","timestamp":500},
            "b":{"id":"b","parentId":"u","role":"assistant","content":"current","timestamp":300},
            "c":{"id":"c","parentId":"a","role":"tool","content":"tool output"},
            "d":{"id":"d","parentId":"c","role":"user","content":"follow up"},
            "e":{"id":"e","parentId":"d","role":"assistant","content":[{"type":"text","text":"earlier answer"},{"type":"image_url","url":"hidden"}],"reasoning":"detail","timestamp":400},
            "f":{"id":"f","parentId":"a","role":"user","content":"edited question","timestamp":600}
        })).unwrap();
        assert_eq!(branches.count(), 3);
        let path = |i| {
            branches
                .branch(i)
                .unwrap()
                .messages
                .into_iter()
                .map(|m| m.text)
                .collect::<Vec<_>>()
        };
        assert_eq!(path(0), ["original", "current"]);
        assert_eq!(path(1), ["original", "prior", "edited question"]);
        assert_eq!(
            path(2),
            ["original", "prior", "follow up", "earlier answer"]
        );
        assert!(!branches.branch(0).unwrap().omitted && branches.branch(2).unwrap().omitted);
        assert_eq!(branches.summary(2).unwrap().messages, 4);
        assert!(branches.summary(1).unwrap().last.user);
        assert!(branches.branch(3).is_none());
    }

    #[test]
    fn branch_search_visits_shared_text_once_and_prefers_the_latest_match_on_each_path() {
        let history = parse(
            "active",
            json!({
                "a":{"id":"a","parentId":null,"role":"user","content":"match one"},
                "b":{"id":"b","parentId":"a","role":"tool","content":"match hidden"},
                "active":{"id":"active","parentId":"b","role":"assistant","content":"answer"},
                "c":{"id":"c","parentId":"a","role":"assistant","content":"match two"},
                "d":{"id":"d","parentId":"c","role":"user","content":"retry"},
                "e":{"id":"e","parentId":null,"role":"user","content":"other"},
                "f":{"id":"f","parentId":"a","role":"assistant","content":"alternative"}
            }),
        )
        .unwrap();
        let mut seen = 0;
        let results = history.latest_matches(|m| {
            seen += 1;
            m.text.strip_prefix("match ").map(str::to_owned)
        });
        assert_eq!(seen, 6);
        assert_eq!(
            results,
            [
                (0, "one".to_string()),
                (1, "two".to_string()),
                (3, "one".to_string())
            ]
        );
    }

    #[test]
    fn malformed_alternatives_never_replace_the_active_branch() {
        let data = json!({
            "u":{"id":"u","parentId":null,"role":"user","content":"ok"},
            "a":{"id":"a","parentId":"u","role":"assistant","content":"valid"},
            "b":{"id":"b","parentId":"b","role":"assistant","content":"cycle"},
            "d":{"id":"d","parentId":"missing","role":"assistant","content":"orphan"},
            "e":{"id":"wrong","parentId":"u","role":"assistant","content":"mistyped"},
            "f":{"id":"f","parentId":"u","role":"assistant","content":"x".repeat(MAX_BYTES)}
        });
        assert_eq!(parse("a", data.clone()).unwrap().count(), 1);
        for bad in ["b", "d", "e", "f", "missing"] {
            assert!(parse(bad, data.clone()).is_err());
        }
    }

    #[test]
    fn depth_is_bounded_and_an_active_interior_message_stays_first() {
        let mut nodes = json!({});
        for n in 0..=MAX_MESSAGES {
            let id = n.to_string();
            nodes[&id] = json!({"id":id, "parentId":n.checked_sub(1).map(|p|p.to_string()), "role":"assistant", "content":"yes"});
        }
        let history = parse("511", nodes.clone()).unwrap();
        assert_eq!(history.count(), 1);
        assert_eq!(history.summary(0).unwrap().messages, MAX_MESSAGES);
        assert!(parse("512", nodes).is_err());
    }
}
