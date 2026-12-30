//! Build a single immutable, reviewable create request. The receiving server
//! controls retention. No existing chat identifier is accepted as a target.
use super::{Server, Updates, configured, request, updates::Baseline, valid_id};
use crate::{diagnostic_text::approval_multiline_text, openrouter::saved::Transcript};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::fmt::Write;
use zeroize::Zeroizing;

/// An in-memory link to one confirmed export. The server supplies a chat ID,
/// never a browser destination or credentials.
pub struct CreatedChat {
    server: Server,
    id: String,
    url: String,
    baseline: Baseline,
}

impl CreatedChat {
    fn confirm(server: &Server, data: &[u8], baseline: Baseline) -> Result<Self> {
        #[derive(Deserialize)]
        struct Created {
            id: String,
        }
        let created = serde_json::from_slice::<Created>(data)
            .ok()
            .filter(|c| valid_id(&c.id))
            .context("Missing chat confirmation. Check Open WebUI before retrying.")?;
        let url = super::chat_url(server, &created.id)?;
        Ok(Self {
            server: server.clone(),
            id: created.id,
            baseline,
            url,
        })
    }

    pub fn server_name(&self) -> &str {
        &self.server.name
    }

    pub fn server(&self) -> &Server {
        &self.server
    }

    pub fn updates(&self, cancelled: impl Fn() -> bool) -> Result<Updates> {
        let body = request(&self.server, &self.id, None, None, cancelled)?;
        self.baseline.since(&self.id, &body)
    }

    pub fn url(&self) -> &str {
        &self.url
    }
}

pub struct Upload {
    server: Server,
    title: String,
    preview: String,
    body: Zeroizing<Vec<u8>>,
    baseline: Baseline,
}

impl Upload {
    /// Only these reported model labels are part of a chat export.
    pub fn includes_model(label: &str) -> bool {
        !label.is_empty() && label.len() <= 256 && !label.chars().any(char::is_control)
    }

    pub fn prepare(title: &str, data: Transcript) -> Result<Self> {
        let server =
            configured()?.context("Set up Open WebUI history under Model settings first.")?;
        Self::build(server, title.trim(), data)
    }

    fn build(server: Server, title: &str, data: Transcript) -> Result<Self> {
        ensure!(
            !title.trim().is_empty()
                && title.chars().count() <= 96
                && !title.chars().any(char::is_control),
            "Choose a single-line name of up to 96 characters"
        );
        ensure!(
            (1..=13).contains(&data.turns.len()) && !data.evidence.trim().is_empty(),
            "Complete an analysis before creating a chat"
        );
        let now = chrono::Utc::now();
        let mut messages = Map::<String, Value>::new();
        let mut models = Vec::new();
        let mut preview = String::new();
        let mut previous: Option<String> = None;
        let mut baseline = Baseline::default();
        let mut total = 0;
        for (i, exchange) in data.turns.into_iter().enumerate() {
            let mut input = if i == 0 {
                format!("{}\n\n{}", data.task.purpose(), data.evidence)
            } else {
                String::new()
            };
            if let Some(attachment) = exchange.attachment {
                if !input.is_empty() {
                    input.push_str("\n\n");
                }
                input.push_str(attachment.label());
                input.push('\n');
                input.push_str(&attachment);
            }
            if !exchange.question.is_empty() {
                if !input.is_empty() {
                    input.push_str("\n\nQuestion\n");
                }
                input.push_str(&exchange.question);
            }
            let answer = exchange.reply.text;
            ensure!(
                !input.trim().is_empty() && !answer.trim().is_empty(),
                "Incomplete analysis turn"
            );
            total += input.len() + answer.len();
            ensure!(
                total <= 512 * 1024,
                "This conversation exceeds the 512 KiB chat limit."
            );
            let model = exchange.reply.model.filter(|s| Self::includes_model(s));
            if let Some(name) = &model
                && !models.contains(name)
            {
                models.push(name.clone());
            }
            let user_id = format!("u-{:032x}", rand::random::<u128>());
            let reply_id = format!("a-{:032x}", rand::random::<u128>());
            baseline.record(&user_id, true, &input);
            baseline.record(&reply_id, false, &answer);
            if let Some(parent) = &previous {
                messages.get_mut(parent).expect("previous reply")["childrenIds"] = json!([user_id]);
            }
            messages.insert(user_id.clone(), json!({
                "id":user_id,"role":"user","content":input,"parentId":previous,
                "childrenIds":[reply_id],"timestamp":now.timestamp(),"models":model.iter().collect::<Vec<_>>(),
            }));
            let mut reply = json!({
                "id":reply_id,"role":"assistant","content":answer,"parentId":user_id,
                "childrenIds":[],"timestamp":now.timestamp(),"done":true,
            });
            let _ = writeln!(
                preview,
                "You · {}\n{}\n",
                i + 1,
                approval_multiline_text(&input)
            );
            let _ = write!(preview, "Assistant · {}", i + 1);
            if let Some(model) = model {
                let _ = write!(preview, " · {}", approval_multiline_text(&model));
                reply["model"] = Value::String(model);
            }
            let _ = writeln!(preview, "\n{}\n", approval_multiline_text(&answer));
            messages.insert(reply_id.clone(), reply);
            previous = Some(reply_id);
        }
        let body = Zeroizing::new(serde_json::to_vec(&json!({"chat":{
            "title":title,"timestamp":now.timestamp_millis(),"models":models,
            "history":{"currentId":previous,"messages":messages}
        }}))?);
        ensure!(
            body.len() <= 2 * 1024 * 1024,
            "This chat is too large for export."
        );
        Ok(Self {
            server,
            title: title.into(),
            preview,
            body,
            baseline,
        })
    }

    pub fn server(&self) -> &Server {
        &self.server
    }
    pub fn title(&self) -> &str {
        &self.title
    }
    pub fn preview(&self) -> &str {
        &self.preview
    }

    pub fn submit(self, cancelled: impl Fn() -> bool) -> Result<CreatedChat> {
        let data = request(&self.server, "new", None, Some(&self.body), cancelled)
            .context("Could not confirm creation. Check Open WebUI before retrying.")?;
        CreatedChat::confirm(&self.server, &data, self.baseline)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::openrouter::{Reply, Task, saved::Exchange};

    #[test]
    fn handoff_uses_the_reviewed_base_and_only_a_confirmed_id() -> Result<()> {
        let (mut server, _) = sample();
        let data = br#"{"id":"a-1_B","url":"https://untrusted.invalid/","name":"ignore this"}"#;
        let chat = CreatedChat::confirm(&server, data, Baseline::default())?;
        assert_eq!(chat.server_name(), "private connection");
        assert_eq!(chat.server(), &server);
        assert_eq!(chat.url(), "https://example.org/c/a-1_B");
        for base in ["https://example.org/lab", "https://example.org/lab/"] {
            server.address = base.into();
            assert_eq!(
                CreatedChat::confirm(&server, data, Baseline::default())?.url(),
                "https://example.org/lab/c/a-1_B"
            );
        }
        for bad in [
            "",
            "..",
            "/c/elsewhere",
            "x?key=secret",
            "x#fragment",
            "%2F",
            "https://other",
        ] {
            let body = serde_json::to_vec(&json!({"id":bad}))?;
            assert!(CreatedChat::confirm(&server, &body, Baseline::default()).is_err());
        }
        assert!(CreatedChat::confirm(&server, b"{}", Baseline::default()).is_err());
        server.address = "https://key@example.org/".into();
        assert!(CreatedChat::confirm(&server, data, Baseline::default()).is_err());
        Ok(())
    }

    fn sample() -> (Server, Transcript) {
        let server: Server = serde_json::from_value(json!({
            "name":"private connection","address":"https://example.org/","revision":14
        }))
        .unwrap();
        (
            server,
            Transcript {
                task: Task::CommandOutput,
                evidence: "first sample [redacted]".into(),
                turns: (0..2)
                    .map(|i| Exchange {
                        question: format!("question {i}"),
                        attachment: (i == 1).then(|| crate::openrouter::Attachment::Viewport {
                            viewport: "new sample".into(),
                        }),
                        reply: Reply {
                            text: format!("answer {i}"),
                            model: Some("example/model".into()),
                            truncated: false,
                            usage: None,
                        },
                    })
                    .collect(),
            },
        )
    }

    #[test]
    fn reviewed_copy_round_trips_as_one_new_chat_path() {
        let (server, mut data) = sample();
        data.turns[0].reply.usage = Some(crate::openrouter::Usage {
            provider: Some(crate::openrouter::ledger::Provider::OpenAI),
            returned_model_differs: true,
            ..Default::default()
        });
        let export = Upload::build(server, "CPU review", data).unwrap();
        let mut request: Value = serde_json::from_slice(&export.body).unwrap();
        assert!(!request.to_string().contains("returned_model_differs"));
        assert_eq!(request["chat"]["title"], "CPU review");
        assert_eq!(request["chat"]["models"], json!(["example/model"]));
        assert!(request.get("id").is_none() && request["chat"].get("id").is_none());
        assert!(!request.to_string().contains("private connection"));
        request["id"] = json!("new-chat");
        let chat = crate::openrouter::webui::parse_chat(
            "new-chat",
            &serde_json::to_vec(&request).unwrap(),
        )
        .unwrap();
        assert_eq!(chat.messages.len(), 4);
        assert!(chat.messages[0].text.contains("first sample [redacted]"));
        assert!(chat.messages[2].text.contains("new sample"));
        assert!(chat.messages[2].text.contains("Attached pane snapshot"));
        assert_eq!(chat.messages[3].text, "answer 1");
        for message in &chat.messages {
            assert!(export.preview().contains(&message.text));
        }
        let history = &request["chat"]["history"];
        let mut child = history["currentId"].as_str().unwrap();
        for _ in 0..3 {
            let parent = history["messages"][child]["parentId"].as_str().unwrap();
            assert_eq!(history["messages"][parent]["childrenIds"], json!([child]));
            child = parent;
        }
        assert!(history["messages"][child]["parentId"].is_null());
    }

    #[test]
    fn incomplete_or_oversized_exports_are_refused_before_contacting_a_server() {
        let (server, mut data) = sample();
        data.turns[0].reply.text = "a".repeat(512 * 1024);
        assert!(Upload::build(server, "test", data).is_err());
        let (server, mut data) = sample();
        data.turns.clear();
        assert!(Upload::build(server, "test", data).is_err());
    }
}
