//! Open WebUI chat history is independent of OpenRouter model requests.
mod connection;
mod upload;
use anyhow::{Context, Result, bail, ensure};
pub use connection::{Server, configured, forget, save};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
pub use upload::Upload;

#[derive(Deserialize)]
pub struct Title {
    pub id: String,
    pub title: String,
    pub updated_at: Option<i64>,
}

pub struct Message {
    pub user: bool,
    pub text: String,
}

pub struct Chat {
    pub messages: Vec<Message>,
    pub omitted: bool,
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
}

fn request(
    server: &Server,
    suffix: &str,
    query: Option<(&str, usize)>,
    body: Option<&[u8]>,
    cancelled: impl Fn() -> bool,
) -> Result<Vec<u8>> {
    let (base, mut headers) = connection::credentials(server)?;
    if body.is_some() {
        headers.extend("Content-Type: application/json\r\n".encode_utf16());
    }
    let mut url = base.join("api/v1/chats/")?;
    if !suffix.is_empty() {
        url.path_segments_mut()
            .map_err(|_| anyhow::anyhow!("Invalid server address"))?
            .pop_if_empty()
            .push(suffix);
    }
    if let Some((text, page)) = query {
        let mut params = url.query_pairs_mut();
        if !text.is_empty() {
            params.append_pair("text", text);
        }
        params.append_pair("page", &page.to_string());
    }
    let (status, data) = crate::https::request(
        &url,
        crate::https::Request::Json {
            headers: &headers,
            body,
        },
        if query.is_some() {
            512 * 1024
        } else {
            4 * 1024 * 1024
        },
        cancelled,
    )?;
    match status {
        200 => Ok(data),
        401 | 403 => bail!("Access denied. Check your Open WebUI API key and chat permissions."),
        300..=399 => bail!("Open WebUI redirected the request. Configure the final server URL."),
        _ => bail!("Open WebUI returned HTTP {status}"),
    }
}

pub fn titles(
    server: &Server,
    query: &str,
    page: usize,
    cancelled: impl Fn() -> bool,
) -> Result<Vec<Title>> {
    let query = query.trim();
    ensure!(
        query.len() <= 512 && !query.chars().any(char::is_control) && (1..=100_000).contains(&page),
        "Use a single-line search of up to 512 bytes"
    );
    let bytes = request(
        server,
        if query.is_empty() { "" } else { "search" },
        Some((query, page)),
        None,
        cancelled,
    )?;
    let titles: Vec<Title> = serde_json::from_slice(&bytes)
        .map_err(|_| anyhow::anyhow!("Open WebUI did not return a chat list"))?;
    let mut ids = HashSet::new();
    ensure!(
        titles.len() <= 256
            && titles
                .iter()
                .all(|row| valid_id(&row.id) && row.title.len() <= 4096 && ids.insert(&row.id)),
        "Invalid Open WebUI chat list"
    );
    Ok(titles)
}

pub fn open(server: &Server, id: &str, cancelled: impl Fn() -> bool) -> Result<Chat> {
    ensure!(valid_id(id), "Invalid chat identifier");
    parse_chat(id, &request(server, id, None, None, cancelled)?)
}

#[derive(Deserialize)]
struct Response {
    id: String,
    chat: Data,
}
#[derive(Deserialize)]
struct Data {
    history: History,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct History {
    current_id: String,
    messages: HashMap<String, serde_json::Value>,
}

fn parse_chat(id: &str, bytes: &[u8]) -> Result<Chat> {
    const INVALID: &str = "Open WebUI returned an incomplete or invalid chat branch";
    let response: Response = serde_json::from_slice(bytes).map_err(|_| anyhow::anyhow!(INVALID))?;
    ensure!(response.id == id, INVALID);
    let history = response.chat.history;
    let mut next = Some(history.current_id.as_str());
    let mut seen = HashSet::new();
    let mut messages = Vec::new();
    let mut omitted = false;
    let mut size = 0;
    // Only follow the active branch. Other generations and hidden reasoning
    // must never be folded into a quoted conversation.
    while let Some(key) = next {
        ensure!(!key.is_empty() && seen.insert(key), INVALID);
        ensure!(
            seen.len() <= 512,
            "Open WebUI chat branch exceeds 512 messages"
        );
        let node = history.messages.get(key).context(INVALID)?;
        ensure!(node["id"].as_str() == Some(key), INVALID);
        next = match node.get("parentId") {
            Some(serde_json::Value::Null) => None,
            Some(serde_json::Value::String(parent)) => Some(parent.as_str()),
            _ => bail!(INVALID),
        };
        let user = match node["role"].as_str() {
            Some("user") => true,
            Some("assistant") => false,
            _ => {
                omitted = true;
                continue;
            }
        };
        let text = match &node["content"] {
            serde_json::Value::String(s) => s.clone(),
            serde_json::Value::Array(parts) => parts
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
            omitted = true;
            continue;
        }
        size += text.len();
        ensure!(
            size <= 512 * 1024,
            "Open WebUI chat branch exceeds 512 KiB of text"
        );
        messages.push(Message { user, text });
    }
    ensure!(
        !messages.is_empty(),
        "This chat has no readable user or assistant text"
    );
    messages.reverse();
    Ok(Chat { messages, omitted })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn active_path_only_and_no_external_content() {
        let input = json!({"id":"thread","chat":{"history":{
        "currentId":"other","messages":{
            "start":{"id":"start","role":"user","parentId":null,"content":[{"type":"text","text":"why?"},{"type":"image_url","url":"private"}]},
            "wrong":{"id":"wrong","role":"assistant","parentId":"start","content":"unused"},
            "cmd":{"id":"cmd","role":"tool","parentId":"start","content":"hidden"},
            "other":{"id":"other","role":"assistant","parentId":"cmd","content":"the answer","reasoning":"private"}
        }}}});
        let chat = parse_chat("thread", &serde_json::to_vec(&input).unwrap()).unwrap();
        assert_eq!(chat.messages.len(), 2);
        assert!(chat.omitted);
        assert!(chat.messages[0].user && !chat.messages[1].user);
        assert_eq!(chat.messages[0].text, "why?");
        assert_eq!(chat.messages[1].text, "the answer");
    }

    #[test]
    fn invalid_trees_are_never_silently_combined() {
        for parent in ["missing", "id"] {
            let data = json!({"id":"thread","chat":{"history":{"currentId":"id","messages":{
                "id":{"id":"id","role":"user","parentId":parent,"content":"text"}
            }}}});
            let bytes = serde_json::to_vec(&data).unwrap();
            assert!(parse_chat("thread", &bytes).is_err());
            assert!(parse_chat("other", &bytes).is_err());
        }
        for bad in ["", "../a", "a/b", "//other", "%2e", "a?key", "a#b"] {
            assert!(!valid_id(bad));
        }
    }
}
