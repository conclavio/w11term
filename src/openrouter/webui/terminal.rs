//! Read existing Open Terminal runs. The URL, session and optional key belong
//! only to this connection, independent of chat history and model providers.
use super::{connection, valid_id};
use crate::{https, openrouter::InputLimit};
use anyhow::{Result, anyhow, bail, ensure};
use serde::Deserialize;
use std::{collections::HashSet, sync::Arc};
use url::Url;
use zeroize::Zeroizing;

const LIST_RESPONSE: usize = 1024 * 1024;
const MAX_PROCESSES: usize = 256;
const MAX_COMMAND: usize = 16 * 1024;
const TAIL: usize = 100;

// Keep the original capture allowance for a small follow-up so that the
// user can still select the tail locally. Only an explicit larger budget
// increases the download allowance. Lists have a separate, fixed cap.
fn output_bytes(limit: InputLimit) -> usize {
    limit.bytes().max(crate::openrouter::MAX_INPUT)
}

pub struct Connection {
    base: Url,
    headers: Zeroizing<Vec<u16>>,
    owner: Arc<()>,
}

#[derive(Clone)]
pub struct Process {
    owner: Arc<()>,
    id: String,
    pub command: String,
    pub status: String,
    pub exit_code: Option<i32>,
}

/// A local identity for one run across command-list refreshes. Keeps neither
/// the connection headers nor a copy of the original command.
pub struct RunId {
    owner: Arc<()>,
    id: String,
}

impl Process {
    pub fn run_id(&self) -> RunId {
        RunId {
            owner: self.owner.clone(),
            id: self.id.clone(),
        }
    }
}

impl PartialEq for RunId {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.owner, &other.owner) && self.id == other.id
    }
}

impl Eq for RunId {}

pub struct Output {
    pub text: String,
    pub truncated: bool,
    pub status: String,
    pub exit_code: Option<i32>,
}

#[derive(Deserialize)]
struct Entry {
    id: String,
    command: String,
    status: String,
    exit_code: Option<i32>,
}

#[derive(Deserialize)]
struct Status {
    #[serde(flatten)]
    entry: Entry,
    output: Vec<Chunk>,
    next_offset: u64,
    truncated: bool,
}

#[derive(Deserialize)]
struct Chunk {
    #[serde(rename = "type")]
    kind: String,
    data: String,
}

impl Connection {
    pub fn new(url: &str, key: &str, session_id: &str) -> Result<Self> {
        let mut base = connection::base(url.trim())?;
        if !base.path().ends_with('/') {
            base.path_segments_mut()
                .map_err(|_| anyhow!("Invalid Open Terminal base URL"))?
                .push("");
        }
        ensure!(
            key.len() <= 4096
                && key
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-._~+/=".contains(&c)),
            "Invalid Open Terminal API key"
        );
        ensure!(
            session_id.is_empty() || valid_id(session_id),
            "Use up to 128 letters, digits, dashes or underscores for the Open Terminal session ID"
        );

        // Reserve before appending the secret so no unprotected reallocation
        // copies the key. All header values are ASCII.
        let mut headers = Zeroizing::new(Vec::with_capacity(128 + key.len() + session_id.len()));
        headers.extend("Accept: application/json\r\n".encode_utf16());
        if !key.is_empty() {
            headers.extend("Authorization: Bearer ".encode_utf16());
            headers.extend(key.encode_utf16());
            headers.extend("\r\n".encode_utf16());
        }
        if !session_id.is_empty() {
            headers.extend("X-Session-Id: ".encode_utf16());
            headers.extend(session_id.encode_utf16());
            headers.extend("\r\n".encode_utf16());
        }
        Ok(Self {
            base,
            headers,
            owner: Arc::new(()),
        })
    }

    pub fn address(&self) -> &str {
        self.base.as_str()
    }

    pub fn list(&self, cancelled: impl Fn() -> bool) -> Result<Vec<Process>> {
        let data = self.get(&self.base.join("execute")?, LIST_RESPONSE, cancelled)?;
        self.parse_list(&data)
    }

    pub fn output(&self, process: &Process, cancelled: impl Fn() -> bool) -> Result<Output> {
        self.output_with_limit(process, InputLimit::default(), cancelled)
    }

    pub fn output_with_limit(
        &self,
        process: &Process,
        limit: InputLimit,
        cancelled: impl Fn() -> bool,
    ) -> Result<Output> {
        let data = self.get(
            &self.status_url(process)?,
            4 * output_bytes(limit),
            cancelled,
        )?;
        parse_output(process, &data, limit)
    }

    fn status_url(&self, process: &Process) -> Result<Url> {
        ensure!(
            Arc::ptr_eq(&self.owner, &process.owner),
            "Open Terminal connection changed. Refresh the process list."
        );
        Ok(self
            .base
            .join(&format!("execute/{}/status?wait=0&tail={TAIL}", process.id))?)
    }

    fn get(&self, url: &Url, max_bytes: usize, cancelled: impl Fn() -> bool) -> Result<Vec<u8>> {
        ensure!(!cancelled(), "Open Terminal request cancelled");
        let (status, data) = https::request(
            url,
            https::Request::Json {
                headers: &self.headers,
                body: None,
            },
            max_bytes,
            &cancelled,
        )?;
        ensure!(!cancelled(), "Open Terminal request cancelled");
        match status {
            200 => Ok(data),
            300..=399 => bail!("Open Terminal redirected the request. Enter the final server URL."),
            401 | 403 => bail!("Access denied. Check the Open Terminal key and session ID."),
            404 => bail!(
                "Open Terminal endpoint or process not found. Check the URL and refresh the list."
            ),
            _ => bail!("Open Terminal returned HTTP {status}"),
        }
    }

    fn parse_list(&self, data: &[u8]) -> Result<Vec<Process>> {
        let entries: Vec<Entry> = serde_json::from_slice(data)
            .map_err(|_| anyhow!("Expected an Open Terminal process list"))?;
        ensure!(
            entries.len() <= MAX_PROCESSES,
            "Open Terminal returned more than {MAX_PROCESSES} processes. Select a narrower session."
        );
        let mut ids = HashSet::new();
        for entry in &entries {
            ensure!(
                valid_id(&entry.id) && ids.insert(&entry.id),
                "Invalid or duplicate Open Terminal process ID"
            );
            ensure!(
                !entry.command.trim().is_empty() && entry.command.len() <= MAX_COMMAND,
                "Open Terminal command is empty or exceeds 16 KiB"
            );
            validate_status(&entry.status)?;
        }
        Ok(entries
            .into_iter()
            .map(|entry| Process {
                owner: self.owner.clone(),
                id: entry.id,
                command: entry.command,
                status: entry.status,
                exit_code: entry.exit_code,
            })
            .collect())
    }
}

fn validate_status(status: &str) -> Result<()> {
    ensure!(
        status.len() <= 32 && valid_id(status),
        "Invalid Open Terminal process status"
    );
    Ok(())
}

fn parse_output(process: &Process, data: &[u8], limit: InputLimit) -> Result<Output> {
    let status: Status = serde_json::from_slice(data)
        .map_err(|_| anyhow!("Expected an Open Terminal process status with output chunks"))?;
    ensure!(
        status.entry.id == process.id && status.entry.command == process.command,
        "Open Terminal process changed. Refresh the process list."
    );
    validate_status(&status.entry.status)?;
    let count = status.output.len();
    ensure!(
        count <= TAIL && status.next_offset >= count as u64,
        "Invalid Open Terminal output range"
    );
    let mut bytes = 0;
    for chunk in &status.output {
        ensure!(
            matches!(chunk.kind.as_str(), "stdout" | "stderr" | "output"),
            "Unsupported Open Terminal output type"
        );
        bytes += chunk.data.len();
    }
    let max = output_bytes(limit);
    if bytes > max {
        if let Some(minimum) = InputLimit::CHOICES.iter().find(|l| l.bytes() >= bytes) {
            bail!(
                "Open Terminal returned {bytes} bytes. Choose {} or more and read the output again.",
                minimum.label()
            );
        }
        bail!("Open Terminal returned {bytes} bytes, above the 1024 KiB maximum.");
    }
    let mut text = String::with_capacity(bytes);
    for chunk in status.output {
        // Chunks are stream fragments. The line boundaries are in data.
        text.push_str(&chunk.data);
    }
    Ok(Output {
        text,
        truncated: status.truncated || status.next_offset > count as u64,
        status: status.entry.status,
        exit_code: status.entry.exit_code,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const LIST: &[u8] = br#"[{"id":"process-1","command":"uptime","status":"running","exit_code":null,"log_path":"/private/log"}]"#;

    fn connection() -> Connection {
        Connection::new("http://127.0.0.1:1234/lab", "", "").unwrap()
    }

    #[test]
    fn uses_only_explicit_headers_and_preserves_base_path() {
        let public = connection();
        assert_eq!(
            String::from_utf16(&public.headers).unwrap(),
            "Accept: application/json\r\n"
        );
        let private =
            Connection::new("https://example.org/lab/", "test-key", "session-123").unwrap();
        assert_eq!(
            String::from_utf16(&private.headers).unwrap(),
            "Accept: application/json\r\nAuthorization: Bearer test-key\r\nX-Session-Id: session-123\r\n"
        );
        assert_eq!(private.address(), "https://example.org/lab/");
        let p = public.parse_list(LIST).unwrap().remove(0);
        assert_eq!(
            public.status_url(&p).unwrap().as_str(),
            "http://127.0.0.1:1234/lab/execute/process-1/status?wait=0&tail=100"
        );
        assert!(connection().status_url(&p).is_err());
        assert!(public.list(|| true).is_err());
        assert!(public.output(&p, || true).is_err());
    }

    #[test]
    fn run_identity_survives_reordering_only_on_the_same_connection() {
        let conn = connection();
        let key = conn.parse_list(LIST).unwrap()[0].run_id();
        let rows = conn
            .parse_list(
                br#"[
            {"id":"process-2","command":"uptime","status":"completed","exit_code":0},
            {"id":"process-1","command":"uptime","status":"completed","exit_code":0}
        ]"#,
            )
            .unwrap();
        assert!(key != rows[0].run_id());
        assert!(key == rows[1].run_id());
        assert!(key != connection().parse_list(LIST).unwrap()[0].run_id());
    }

    #[test]
    fn rejects_unsafe_connection_fields() {
        for address in [
            "",
            "http://example.org",
            "https://user@example.org",
            "https://example.org/?key=x",
        ] {
            assert!(Connection::new(address, "", "").is_err());
        }
        for value in ["bad\r\nX-User-Id: x", "a b", "🥝", &"a".repeat(4097)] {
            assert!(Connection::new("https://example.org", value, "").is_err());
            assert!(Connection::new("https://example.org", "", value).is_err());
        }
    }

    #[test]
    fn rejects_ambiguous_and_oversized_process_lists() {
        let conn = connection();
        let entry = json!({"id":"a","command":"uptime","status":"running"});
        let rejected = |entries| {
            conn.parse_list(&serde_json::to_vec(&entries).unwrap())
                .is_err()
        };
        assert!(rejected(vec![entry.clone(), entry.clone()]));
        assert!(rejected(vec![entry.clone(); MAX_PROCESSES + 1]));
        for (field, value) in [
            ("id", "../x".to_owned()),
            ("id", "a".repeat(129)),
            ("status", "bad\nstatus".to_owned()),
            ("command", "a".repeat(MAX_COMMAND + 1)),
        ] {
            let mut bad = entry.clone();
            bad[field] = json!(value);
            assert!(rejected(vec![bad]));
        }
    }

    #[test]
    fn joins_only_verified_output_fragments_and_accepts_status_changes() {
        let p = connection().parse_list(LIST).unwrap().remove(0);
        let mut response = json!({
            "id":"process-1","command":"uptime","status":"done","exit_code":0,"log_path":"/private/log",
            "output":[{"type":"stdout","data":"up "},{"type":"stderr","data":"一"},{"type":"output","data":" day\n"}],
            "next_offset":3,"truncated":false
        });
        let read = |value: &serde_json::Value| {
            parse_output(
                &p,
                &serde_json::to_vec(value).unwrap(),
                InputLimit::default(),
            )
        };
        let out = read(&response).unwrap();
        assert_eq!(out.text, "up 一 day\n");
        assert_eq!(out.status, "done");
        assert_eq!(out.exit_code, Some(0));
        assert!(!out.truncated);
        response["truncated"] = json!(true);
        assert!(read(&response).unwrap().truncated);
        for (field, value) in [
            ("command", json!("different")),
            ("id", json!("different")),
            ("next_offset", json!(1)),
            ("output", json!([{"type":"unknown","data":"?"}])),
            (
                "output",
                json!([{"type":"stdout","data":"x".repeat(output_bytes(InputLimit::default()) + 1)}]),
            ),
        ] {
            let mut bad = response.clone();
            bad[field] = value;
            assert!(read(&bad).is_err());
        }
        response["output"] = json!(vec![json!({"type":"stdout","data":"x"}); TAIL + 1]);
        response["next_offset"] = json!(TAIL + 1);
        assert!(read(&response).is_err());
    }

    #[test]
    fn larger_status_reads_are_explicit_and_count_all_decoded_stream_bytes() {
        let p = connection().parse_list(LIST).unwrap().remove(0);
        let sample = |bytes: usize| {
            serde_json::to_vec(&json!({
            "id":"process-1","command":"uptime","status":"done","next_offset":2,"truncated":false,
            "output":[{"type":"stdout","data":"x".repeat(bytes - 3)},{"type":"stderr","data":"雪"}]
        })).unwrap()
        };
        for limit in InputLimit::CHOICES {
            let max = limit.bytes().max(256 * 1024);
            let out = parse_output(&p, &sample(max), limit).unwrap();
            assert_eq!(out.text.len(), max);
            assert!(out.text.ends_with('雪'));
            let err = parse_output(&p, &sample(max + 1), limit)
                .err()
                .unwrap()
                .to_string();
            if max == crate::openrouter::HARD_INPUT {
                assert!(err.contains("1024 KiB maximum"));
            } else {
                assert!(err.contains(&format!("Choose {} KiB or more", (max / 1024) * 2)));
            }
        }
        assert!(
            parse_output(&p, &sample(700 * 1024), InputLimit::default())
                .err()
                .unwrap()
                .to_string()
                .contains("Choose 1024 KiB or more")
        );
    }
}
