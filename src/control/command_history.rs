use super::*;
use wezterm_term::CompletedCommand;

#[derive(Debug, Serialize, Deserialize)]
pub struct CommandOutputFile {
    pub path: PathBuf,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub overwrite: bool,
}

impl CommandOutputFile {
    fn validate(&self) -> Result<()> {
        ensure!(
            self.path.is_absolute(),
            "command output path must be absolute"
        );
        ensure!(
            self.path.file_name().is_some(),
            "Choose a command output file name"
        );
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CommandStatus {
    #[default]
    All,
    Failed,
    Succeeded,
    Unknown,
}

impl CommandStatus {
    pub fn matches(self, exit_code: Option<i32>) -> bool {
        match self {
            Self::All => true,
            Self::Failed => exit_code.is_some_and(|code| code != 0),
            Self::Succeeded => exit_code == Some(0),
            Self::Unknown => exit_code.is_none(),
        }
    }

    pub(super) fn is_all(&self) -> bool {
        *self == Self::All
    }
}

pub(super) fn baseline_json(
    stats: Option<crate::command_timing::RunBaseline>,
    elapsed_ms: Option<u64>,
) -> Value {
    // Preserve exact integer milliseconds for odd sample counts, and the
    // half-millisecond midpoint when the two middle values differ by an odd amount.
    let milliseconds = |twice: i128| {
        if twice % 2 == 0 {
            json!(twice / 2)
        } else {
            json!(twice as f64 / 2.0)
        }
    };
    json!({
        "count": stats.map_or(0, |b| b.count),
        "median_ms": stats.map(|b| milliseconds(b.twice_median_ms as i128)),
        "delta_ms": stats.zip(elapsed_ms).map(|(b,ms)| milliseconds(b.twice_delta_ms(ms))),
        "nearest_id": stats.map(|b| b.nearest_id),
        "fastest_id": stats.map(|b| b.fastest_id),
        "slowest_id": stats.map(|b| b.slowest_id),
    })
}

impl Registry {
    pub(super) async fn list_commands(&self, pane: u64, status: CommandStatus) -> Result<Value> {
        let (frame, _) = Self::capture(&self.pane(pane)?).await?;
        let commands: Vec<_> = frame
            .command_history
            .iter()
            .rev()
            .filter(|entry| status.matches(entry.exit_code))
            .map(|entry| {
                json!({
                    "id": entry.id,
                    "command": entry.command,
                    "reported_directory": entry.reported_directory.as_deref(),
                    "started_unix_ms": entry.timing.started_unix_ms,
                    "finished_unix_ms": entry.timing.finished_unix_ms,
                    "duration_ms": entry.timing.duration_ms,
                    "exit_code": entry.exit_code,
                    "output_available": entry.output.is_ok(),
                })
            })
            .collect();
        Ok(json!({
            "pane": pane,
            "connection_generation": frame.connection_generation,
            "latest_id": frame.latest_command_id,
            "commands": commands,
        }))
    }

    /// Return measurements only. In particular, never expose the text and
    /// directory used to match earlier captures in this connection.
    pub(super) async fn command_runs(
        &self,
        pane: u64,
        connection_generation: u64,
        id: u64,
    ) -> Result<Value> {
        let (frame, _) = Self::capture(&self.pane(pane)?).await?;
        check_generation(&frame, pane, connection_generation)?;
        let link = crate::events::CommandLink {
            generation: connection_generation,
            id,
        };
        let selected = frame
            .command_for_link(link)
            .with_context(|| format!("command {id} is not retained in pane {pane}"))?;
        let runs: Vec<_> = frame
            .command_runs(link)
            .map(|entry| {
                json!({
                    "id": entry.id,
                    "finished_unix_ms": entry.timing.finished_unix_ms,
                    "duration_ms": entry.timing.duration_ms,
                    "exit_code": entry.exit_code,
                    "output_available": entry.output.is_ok(),
                })
            })
            .collect();
        ensure!(
            !runs.is_empty(),
            "The selected capture has no recorded command line"
        );
        Ok(json!({
            "pane": pane, "connection_generation": connection_generation, "id": id, "runs":runs,
            "baseline": baseline_json(frame.command_run_baseline(link), selected.timing.duration_ms),
        }))
    }

    pub(super) async fn get_command(
        &self,
        pane: u64,
        id: u64,
        connection_generation: u64,
        output_file: Option<CommandOutputFile>,
    ) -> Result<Value> {
        if let Some(destination) = &output_file {
            destination.validate()?;
        }
        let entry = self
            .retained_command(pane, id, connection_generation)
            .await?;
        reply_command(pane, connection_generation, entry, output_file).await
    }

    pub(super) async fn retained_command(
        &self,
        pane: u64,
        id: u64,
        connection_generation: u64,
    ) -> Result<Arc<CompletedCommand>> {
        // Resolve the connection and record against the same committed frame.
        let (frame, _) = Self::capture(&self.pane(pane)?).await?;
        check_generation(&frame, pane, connection_generation)?;
        frame
            .command_for_link(crate::events::CommandLink {
                generation: connection_generation,
                id,
            })
            .cloned()
            .with_context(|| format!("command {id} is not retained in pane {pane}"))
    }

    pub(super) async fn wait_command(
        &self,
        pane: u64,
        after_id: u64,
        connection_generation: u64,
        timeout_seconds: u64,
        command: Option<&str>,
        output_file: Option<CommandOutputFile>,
    ) -> Result<Value> {
        ensure!(
            (1..=3600).contains(&timeout_seconds),
            "wait timeout must be 1..=3600 seconds"
        );
        if let Some(destination) = &output_file {
            destination.validate()?;
        }
        let target = self.pane(pane)?;
        let events = if connection_generation == 0 {
            None
        } else {
            Some(Self::pane_events(&target).await?)
        };
        let frames = Self::live_frames(&target).await?;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout_seconds);
        let wait = async {
            let mut cursor = after_id;
            loop {
                let frame = frames.load();
                check_generation(&frame, pane, connection_generation)?;
                if let Some(entry) = matching_command(&frame, &mut cursor, command)? {
                    return Ok::<_, anyhow::Error>(Arc::clone(entry));
                }
                ensure!(
                    tokio::time::Instant::now() < deadline
                        && frames.changed(frame.generation, deadline).await,
                    "wait-command timed out without a matching completed command"
                );
            }
        };
        const STALE: &str =
            "The pane connection changed or is no longer active; no command was accepted";
        let entry = tokio::select! {
            biased;
            _ = async {
                match &events {
                    Some(events) => events.terminal_connection_changed(connection_generation).await,
                    None => std::future::pending().await,
                }
            } => anyhow::bail!(STALE),
            _ = target.input.closed() => anyhow::bail!("pane is closed"),
            result = wait => result?,
        };
        ensure!(
            events.is_none_or(|events| events.terminal_connection_is(connection_generation)),
            STALE
        );
        reply_command(pane, connection_generation, entry, output_file).await
    }

    pub(super) async fn wait_command_capture(
        &self,
        pane: u64,
        start_token: u64,
        timeout_seconds: u64,
        output_file: Option<CommandOutputFile>,
    ) -> Result<Value> {
        ensure!(
            (1..=3600).contains(&timeout_seconds),
            "wait timeout must be 1..=3600 seconds"
        );
        if let Some(destination) = &output_file {
            destination.validate()?;
        }
        let (reply, response) = oneshot::channel();
        let mut pending = PendingCommandWait {
            input: self.pane(pane)?.input,
            response,
        };
        pending
            .input
            .send(Command::WaitCommandCapture { start_token, reply })
            .context("pane is closed")?;
        let capture =
            tokio::time::timeout(Duration::from_secs(timeout_seconds), &mut pending.response)
                .await
                .context("wait-command timed out before the selected capture completed")?
                .context("pane closed before command completion")?
                .map_err(anyhow::Error::msg)?;
        drop(pending);
        let mut result = reply_command(
            pane,
            capture.connection_generation,
            capture.command,
            output_file,
        )
        .await?;
        result["start_token"] = start_token.into();
        Ok(result)
    }
}

pub(super) fn check_generation(frame: &Snapshot, pane: u64, expected: u64) -> Result<()> {
    ensure!(
        frame.connection_generation == expected,
        "pane {pane} connection generation changed (requested {expected}, current {})",
        frame.connection_generation
    );
    Ok(())
}

fn matching_command<'a>(
    frame: &'a Snapshot,
    cursor: &mut u64,
    command: Option<&str>,
) -> Result<Option<&'a Arc<CompletedCommand>>> {
    let after_id = *cursor;
    ensure!(
        after_id <= frame.latest_command_id,
        "command ID is ahead of this pane; check the instance and pane ID"
    );
    if after_id == frame.latest_command_id {
        return Ok(None);
    }
    let mut newer = frame
        .command_history
        .iter()
        .skip_while(|entry| entry.id <= after_id)
        .peekable();
    ensure!(
        newer.peek().is_some_and(|entry| entry.id == after_id + 1),
        "command history is no longer retained immediately after ID {after_id}; get a new cursor with list-commands"
    );
    let matched =
        newer.find(|entry| command.is_none_or(|text| entry.command.as_deref() == Some(text)));
    if matched.is_none() {
        // These entries were seen and rejected. Their later eviction is safe.
        *cursor = frame.latest_command_id;
    }
    Ok(matched)
}

async fn reply_command(
    pane: u64,
    connection_generation: u64,
    entry: Arc<CompletedCommand>,
    output_file: Option<CommandOutputFile>,
) -> Result<Value> {
    let output = if output_file.is_none() {
        entry.output.as_ref().ok()
    } else {
        None
    };
    let mut result = json!({
        "pane": pane,
        "connection_generation": connection_generation,
        "id": entry.id,
        "command": entry.command,
        "reported_directory": entry.reported_directory.as_deref(),
        "started_unix_ms": entry.timing.started_unix_ms,
        "finished_unix_ms": entry.timing.finished_unix_ms,
        "duration_ms": entry.timing.duration_ms,
        "exit_code": entry.exit_code,
        "output": output,
        "output_error": entry.output.as_ref().err(),
    });
    if let Some(CommandOutputFile { path, overwrite }) = output_file {
        let published = tokio::task::spawn_blocking(move || {
            let text = entry.output.as_deref().map_err(|error| {
                anyhow::anyhow!("command {} output is unavailable: {error}", entry.id)
            })?;
            crate::transcript::save(&path, text, overwrite)?;
            Ok::<_, anyhow::Error>(json!({"path": path, "bytes": text.len()}))
        })
        .await??;
        result["output_file"] = published;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{options::Source, session::Session};

    #[test]
    fn inspector_and_history_use_the_same_exact_median_and_signed_delta() {
        let baseline = crate::command_timing::RunBaseline::from_earlier(
            [(2, Some(0), Some(4)), (3, Some(0), Some(7))].into_iter(),
        );
        let before = baseline_json(baseline, Some(4));
        assert_eq!(before["median_ms"], 5.5);
        assert_eq!(before["delta_ms"], -1.5);
        assert_eq!(before["nearest_id"], 3);
        assert_eq!(baseline_json(baseline, Some(6))["delta_ms"], 0.5);
        assert!(baseline_json(baseline, None)["delta_ms"].is_null());
        assert_eq!(
            baseline_json(None, Some(400)),
            json!({"count":0, "median_ms":null, "delta_ms":null,
                "nearest_id":null, "fastest_id":null, "slowest_id":null})
        );
    }

    fn pane(bytes: &str) -> (Registry, Session) {
        let session = Session::start_sized(
            Source::Demo,
            TerminalSize {
                cols: 24,
                rows: 3,
                ..Default::default()
            },
        );
        session.input.send(Command::Paste(bytes.into())).unwrap();
        session.input.send(Command::SetReadOnly(true)).unwrap();
        let registry = Registry::default();
        registry.replace([Pane {
            id: 23,
            tab_id: 31,
            tab_title: None,
            pane_name: None,
            label: "background pane".into(),
            read_only: true,
            capture: None,
            active: false,
            visible: false,
            input: session.input.clone(),
        }]);
        (registry, session)
    }

    async fn execute(registry: &Registry, request: Value) -> Result<Value> {
        registry
            .execute(
                serde_json::from_value(request)?,
                Arc::new(|_, _, _| unreachable!()),
            )
            .await
    }

    #[tokio::test]
    async fn command_runs_only_reports_measurements_through_the_requested_capture() {
        let (registry, _session) = pane(concat!(
            "\x1b]7;file://host/private\x07",
            "\x1b]133;C;cmdline_url=private\x07secret\x1b]133;D;0\x07\r\n",
            "\x1b]133;C;cmdline_url=private\x07secret\x1b]133;D;7\x07\r\n",
            "\x1b]133;C;cmdline_url=PRIVATE\x07secret\x1b]133;D;0\x07\r\n",
            "\x1b]133;C;cmdline_url=private\x07secret\x1b]133;D;3\x07\r\n",
            "\x1b]133;C;cmdline_url=private\x07secret\x1b]133;D;0\x07\r\n",
            "\x1b]133;D;9\x07",
        ));
        let list = execute(&registry, json!({"verb":"list-commands","pane":23}))
            .await
            .unwrap();
        let generation = list["connection_generation"].as_u64().unwrap();
        let request = |id: u64, generation: u64| json!({"verb":"command-runs","pane":23,"connection_generation":generation,"id":id});
        let result = execute(&registry, request(4, generation)).await.unwrap();
        let commands = list["commands"].as_array().unwrap();
        let row = |id: u64| {
            let entry = commands.iter().find(|entry| entry["id"] == id).unwrap();
            json!({"id":id, "exit_code":entry["exit_code"], "duration_ms":entry["duration_ms"],
                "finished_unix_ms":entry["finished_unix_ms"],"output_available":entry["output_available"]})
        };
        let end = row(4)["duration_ms"].as_i64().unwrap();
        let start = row(1)["duration_ms"].as_i64().unwrap();
        assert_eq!(
            result,
            json!({
                "pane":23,"connection_generation":generation,"id":4,
                "runs":[row(1),row(2),row(4)],
                "baseline":{"count":1,"median_ms":start,"delta_ms":end-start,"nearest_id":1,"fastest_id":1,"slowest_id":1}
            })
        );
        for choice in ["nearest-median", "fastest", "slowest"] {
            let mut query = json!({"verb":"compare-command-output","pane":23,"id":4,
                "connection_generation":generation,"against":{"kind":"timed-run","choice":choice}});
            let report = execute(&registry, query.clone()).await.unwrap();
            assert_eq!(report["before"]["id"], 1);
            assert_eq!(report["duration_delta_ms"], end - start);
            assert_eq!(report["output_matches"], true);
            assert_eq!(report["matches"], false);
            query["id"] = json!(1);
            let error = execute(&registry, query).await.unwrap_err();
            assert!(error.to_string().contains("earlier timed successful run"));
        }
        for (id, login, expected) in [
            (6, generation, "no recorded command"),
            (66, generation, "not retained"),
            (4, generation + 1, "generation changed"),
        ] {
            let message = execute(&registry, request(id, login))
                .await
                .unwrap_err()
                .to_string();
            assert!(message.contains(expected), "{message}");
            assert!(!message.contains("private") && !message.contains("secret"));
        }
        for mut invalid in [request(0, generation), request(4, generation)] {
            if invalid["id"] == 4 {
                invalid
                    .as_object_mut()
                    .unwrap()
                    .remove("connection_generation");
            }
            assert!(serde_json::from_value::<Request>(invalid).is_err());
        }
    }

    #[tokio::test]
    async fn compares_frozen_commands_with_separate_exit_and_text_checks() {
        let (registry, _session) = pane(concat!(
            "\x1b]133;C;cmdline_url=build\x07same\x1b]133;D;0\x07\r\n",
            "\x1b]133;C;cmdline_url=build\x07different\x1b]133;D;7\x07\r\n",
            "\x1b]133;C;cmdline_url=other\x07same\x1b]133;D;7\x07\r\n",
            "\x1b]133;C;cmdline_url=build\x07same\x1b]133;D;7\x07\r\n",
            "\x1b]133;D;1\x07",
        ));
        let list = execute(&registry, json!({"verb":"list-commands","pane":23}))
            .await
            .unwrap();
        let generation = &list["connection_generation"];
        let mut request = json!({"verb":"compare-command-output","pane":23,"id":4,
            "connection_generation":generation,"against":{"kind":"previous"}});
        let result = execute(&registry, request.clone()).await.unwrap();
        assert_eq!(result["before"]["id"], 2);
        assert_eq!(result["exit_codes_match"], true);
        assert_eq!(result["output_matches"], false);
        assert_eq!(
            result["first_difference"],
            json!({"line":1,"reason":"content"})
        );
        assert_eq!(result["matches"], false);
        for private in ["build", "same", "different"] {
            assert!(!result.to_string().contains(private));
        }
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("test.w11diff");
        let mut save = request.clone();
        save["save_comparison"] = json!(path);
        let saved = execute(&registry, save.clone()).await.unwrap();
        assert_eq!(saved["saved_comparison"], json!(path));
        assert!(execute(&registry, save).await.is_err());
        let archive = crate::sftp::ComparisonArchive::open(&path).unwrap();
        assert!(archive.is_pane_text());
        assert!(archive.before().0.ends_with("Capture 2 · exit 7"));
        assert_eq!(archive.before().1, "different");
        assert_eq!(archive.after().1, "same");
        assert!(!std::fs::read_to_string(path).unwrap().contains("build"));
        request["against"] = json!({"kind":"previous-success"});
        let result = execute(&registry, request.clone()).await.unwrap();
        assert_eq!(result["before"]["id"], 1);
        assert_eq!(result["output_matches"], true);
        assert_eq!(result["exit_codes_match"], false);
        assert_eq!(result["matches"], false);
        assert!(result["first_difference"].is_null());
        request["against"] =
            json!({"kind":"capture","pane":23,"connection_generation":generation,"id":3});
        assert_eq!(
            execute(&registry, request.clone()).await.unwrap()["matches"],
            true
        );
        for id in [4, 5, 99] {
            request["against"]["id"] = json!(id);
            assert!(execute(&registry, request.clone()).await.is_err());
        }
        request["against"]["id"] = json!(1);
        request["against"]["connection_generation"] = json!(generation.as_u64().unwrap() + 1);
        assert!(execute(&registry, request.clone()).await.is_err());
        request["id"] = json!(1);
        request["against"] = json!({"kind":"previous"});
        assert!(execute(&registry, request).await.is_err());
    }

    #[tokio::test]
    async fn timestamp_policy_keeps_command_status_and_the_raw_archive() {
        let (registry, _session) = pane(concat!(
            "\x1b]133;C;cmdline_url=test\x072026-12-13T01:00:00Z private\x1b]133;D;0\x07\r\n",
            "\x1b]133;C;cmdline_url=test\x072026-12-13T02:00:00Z private\x1b]133;D;9\x07\r\n",
        ));
        let history = execute(&registry, json!({"verb":"list-commands","pane":23}))
            .await
            .unwrap();
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("pair.w11diff");
        let mut request = json!({"verb":"compare-command-output", "pane":23, "id":2,
            "connection_generation": history["connection_generation"], "against":{"kind":"previous"}});
        assert_eq!(
            execute(&registry, request.clone()).await.unwrap()["output_matches"],
            false
        );
        request["ignore_timestamps"] = json!(true);
        request["save_comparison"] = json!(path);
        let filtered = execute(&registry, request.clone()).await.unwrap();
        assert_eq!(filtered["output_matches"], true);
        assert_eq!(filtered["exact_output_matches"], false);
        assert_eq!(filtered["matches"], false);
        assert_eq!(filtered["exit_codes_match"], false);
        assert!(!filtered.to_string().contains("private"));
        let pair = crate::sftp::ComparisonArchive::open(&path).unwrap();
        assert_eq!(pair.before().1, "2026-12-13T01:00:00Z private");
        assert_eq!(pair.after().1, "2026-12-13T02:00:00Z private");
        request["save_comparison"] = Value::Null;
        request["output_only"] = json!(true);
        request["against"] = json!({"kind":"comparison","path":path,"side":"before"});
        assert_eq!(execute(&registry, request).await.unwrap()["matches"], true);
    }

    #[tokio::test]
    async fn compares_a_fresh_run_with_either_saved_command_and_keeps_the_original() {
        use crate::sftp::ComparisonArchive;
        let (registry, _session) = pane(concat!(
            "\x1b]133;C;cmdline_url=private\x07same\x1b]133;D;7\x07\r\n",
            "\x1b]133;C;cmdline_url=private\x07same\x1b]133;D;0\x07\r\n",
        ));
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("private baseline.w11diff");
        let output = temp.path().join("new.w11diff");
        let history = execute(&registry, json!({"verb":"list-commands","pane":23}))
            .await
            .unwrap();
        let generation = &history["connection_generation"];
        let mut request = json!({"verb":"compare-command-output", "pane":23, "id":2,
            "connection_generation":generation, "against":{"kind":"previous"}, "save_comparison":path});
        execute(&registry, request.clone()).await.unwrap();
        let original = std::fs::read(&path).unwrap();
        request["against"] = json!({"kind":"comparison","path":path,"side":"before"});
        assert!(execute(&registry, request.clone()).await.is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        request["save_comparison"] = json!(output);
        let result = execute(&registry, request.clone()).await.unwrap();
        assert_eq!(result["output_matches"], true);
        assert_eq!(result["exit_codes_match"], false);
        assert_eq!(result["exit_codes_compared"], true);
        assert_eq!(result["matches"], false);
        assert_eq!(
            result["before"],
            json!({"kind":"comparison","side":"before","exit_code":7,"bytes":4,"lines":1,
                "duration_ms":history["commands"][1]["duration_ms"]})
        );
        assert!(result["before"]["duration_ms"].is_u64());
        assert_eq!(
            result["duration_delta_ms"],
            history["commands"][0]["duration_ms"].as_i64().unwrap()
                - history["commands"][1]["duration_ms"].as_i64().unwrap()
        );
        assert!(!result.to_string().contains("private"));
        assert!(!result.to_string().contains("same"));
        let saved = ComparisonArchive::open(&output).unwrap();
        assert_eq!(saved.command_exit_codes(), Some([Some(7), Some(0)]));
        assert_eq!(saved.before().1, "same");
        assert_eq!(saved.after().1, "same");
        request.as_object_mut().unwrap().remove("save_comparison");
        request["output_only"] = json!(true);
        let text_only = execute(&registry, request.clone()).await.unwrap();
        assert_eq!(text_only["exit_codes_compared"], false);
        assert_eq!(text_only["matches"], true);
        request["output_only"] = json!(false);
        request["against"]["side"] = json!("after");
        assert_eq!(
            execute(&registry, request.clone()).await.unwrap()["matches"],
            true
        );
        request["connection_generation"] = json!(generation.as_u64().unwrap() + 1);
        assert!(execute(&registry, request).await.is_err());
    }

    #[tokio::test]
    async fn saved_command_requires_explicit_text_only_for_unrecorded_status() {
        use crate::sftp::ComparisonArchive;
        let (registry, _session) = pane("\x1b]133;C\x07\x1b]133;D;0\x07");
        let history = execute(&registry, json!({"verb":"list-commands","pane":23}))
            .await
            .unwrap();
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("pane.w11diff");
        let empty = ("exit 9".into(), String::new());
        ComparisonArchive::pane_text(empty.clone(), empty.clone())
            .unwrap()
            .save_new(&path)
            .unwrap();
        let mut request = json!({"verb":"compare-command-output","pane":23,"id":1,
            "connection_generation":history["connection_generation"],
            "against":{"kind":"comparison","side":"before","path":path}});
        assert!(
            execute(&registry, request.clone())
                .await
                .unwrap_err()
                .to_string()
                .contains("--output-only")
        );
        request["output_only"] = json!(true);
        let result = execute(&registry, request.clone()).await.unwrap();
        assert_eq!(result["matches"], true);
        assert_eq!(result["exit_codes_compared"], false);
        assert!(result["exit_codes_match"].is_null());
        let other = temp.path().join("files.w11diff");
        ComparisonArchive::new(empty.clone(), empty)
            .unwrap()
            .save_new(&other)
            .unwrap();
        for invalid in [other, "relative.w11diff".into()] {
            request["against"]["path"] = json!(invalid);
            assert!(execute(&registry, request.clone()).await.is_err());
        }
    }

    #[tokio::test]
    async fn local_expected_output_requires_an_exit_policy_and_never_discloses_input() {
        let (registry, _session) = pane("\x1b]133;C\x07private output\x1b]133;D;7\x07");
        let history = execute(&registry, json!({"verb":"list-commands","pane":23}))
            .await
            .unwrap();
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("private reference.txt");
        std::fs::write(&path, "private output\r\n").unwrap();
        let mut request = json!({"verb":"compare-command-output","pane":23,"id":1,
            "connection_generation":history["connection_generation"],
            "against":{"kind":"file","path":path}});
        assert!(execute(&registry, request.clone()).await.is_err());
        request["output_only"] = json!(true);
        let exact = execute(&registry, request.clone()).await.unwrap();
        assert_eq!(exact["first_difference"]["reason"], "line-ending");
        assert_eq!(exact["matches"], false);
        assert!(exact["exit_codes_match"].is_null());
        request["ignore_line_endings"] = json!(true);
        let text = execute(&registry, request.clone()).await.unwrap();
        assert_eq!(text["matches"], true);
        assert_eq!(text["exit_codes_compared"], false);
        assert!(!text.to_string().contains("private"));
        request["against"]["expected_exit_code"] = json!(7);
        assert!(execute(&registry, request.clone()).await.is_err());
        request["output_only"] = json!(false);
        assert_eq!(
            execute(&registry, request.clone()).await.unwrap()["matches"],
            true
        );
        request["against"]["expected_exit_code"] = json!(0);
        let output = temp.path().join("check.w11diff");
        request["save_comparison"] = json!(output);
        let result = execute(&registry, request.clone()).await.unwrap();
        assert_eq!(result["before"]["kind"], "file");
        assert_eq!(result["output_matches"], true);
        assert_eq!(result["exit_codes_match"], false);
        assert_eq!(result["matches"], false);
        assert!(!result.to_string().contains("private"));
        let saved = crate::sftp::ComparisonArchive::open(&output).unwrap();
        assert_eq!(saved.command_exit_codes(), Some([Some(0), Some(7)]));
        assert_eq!(saved.before().1, "private output\r\n");
        assert!(!saved.before().0.contains("private"));
        request.as_object_mut().unwrap().remove("save_comparison");
        for bytes in [vec![0], vec![255], vec![b'a'; 256 * 1024 + 1]] {
            std::fs::write(&path, bytes).unwrap();
            assert!(execute(&registry, request.clone()).await.is_err());
        }
        request["against"]["path"] = json!("relative.txt");
        assert!(execute(&registry, request).await.is_err());
    }

    #[tokio::test]
    async fn output_search_pages_logical_lines_and_does_not_move_the_pane() {
        let (registry, _session) = pane(concat!(
            "\x1b]133;C\x07WARN.x WARN.X\n\n  warn.X older\x1b]133;D;7\x07\n",
            "\x1b]633;C\x07WARNax\n雪 warn.x in the middle of a wrapped line\x1b]633;D;0\x07\n",
            "\x1b]133;C\x07\x1b[8mwarn.x\x1b[28m ok\x1b]133;D;0\x07\n",
            "\x1b]133;D;8\x07",
        ));
        let target = registry.pane(23).unwrap();
        let before = Registry::capture(&target).await.unwrap().0;
        let mut query =
            json!({"verb":"find-command-output","pane":23,"pattern":"warn.x","limit":2});
        let first = execute(&registry, query.clone()).await.unwrap();
        assert_eq!(first["searched_commands"], 3);
        assert_eq!(first["matched_commands"], 2);
        assert_eq!(first["unavailable_ids"], json!([4]));
        assert_eq!(first["total"], 3);
        assert_eq!(
            first["matches"],
            json!([
                {"id":2,"line":2,"exit_code":0,"text":"雪 warn.x in the middle of a wrapped line"},
                {"id":1,"line":1,"exit_code":7,"text":"WARN.x WARN.X"},
            ])
        );
        assert_eq!(first["next_offset"], 2);
        assert!(first.get("context").is_none());
        query["context"] = json!(50);
        let expanded = execute(&registry, query.clone()).await.unwrap();
        assert_eq!(expanded["matches"], first["matches"]);
        assert_eq!(expanded["next_offset"], first["next_offset"]);
        assert_eq!(
            expanded["context"],
            json!([
                {"id":2,"line":1,"text":"WARNax","selected":false},
                {"id":2,"line":2,"text":"雪 warn.x in the middle of a wrapped line","selected":true},
                {"id":1,"line":1,"text":"WARN.x WARN.X","selected":true},
                {"id":1,"line":2,"text":"","selected":false},
                {"id":1,"line":3,"text":"  warn.X older","selected":false},
            ])
        );
        query["context"] = json!(0);
        query["offset"] = first["next_offset"].clone();
        let last = execute(&registry, query.clone()).await.unwrap();
        assert_eq!(
            last["matches"],
            json!([{"id":1,"line":3,"exit_code":7,"text":"  warn.X older"}])
        );
        assert!(last["next_offset"].is_null());
        assert_eq!(
            last["context"],
            json!([{"id":1,"line":3,"text":"  warn.X older","selected":true}])
        );
        query["offset"] = json!(0);
        query["pattern"] = json!("^WARN.");
        query["regex"] = json!(true);
        query["match_case"] = json!(true);
        query["status"] = json!("failed");
        let failed = execute(&registry, query.clone()).await.unwrap();
        assert_eq!(failed["total"], 1);
        assert_eq!(failed["matches"][0]["id"], 1);
        query["id"] = json!(1);
        assert!(execute(&registry, query.clone()).await.is_err());
        query["connection_generation"] = json!(before.connection_generation);
        assert_eq!(
            execute(&registry, query.clone()).await.unwrap()["matches"],
            failed["matches"]
        );
        query["id"] = json!(750);
        assert!(execute(&registry, query).await.is_err());
        for fields in [
            json!({"pattern":""}),
            json!({"pattern":"a\nb"}),
            json!({"pattern":"[","regex":true}),
            json!({"limit":0}),
            json!({"limit":65}),
            json!({"connection_generation":before.connection_generation + 1}),
            json!({"typo":true}),
        ] {
            let mut bad = json!({"verb":"find-command-output","pane":23,"pattern":"warn"});
            bad.as_object_mut()
                .unwrap()
                .extend(fields.as_object().unwrap().clone());
            assert!(execute(&registry, bad).await.is_err(), "{fields}");
        }
        let after = Registry::capture(&target).await.unwrap().0;
        assert_eq!(before.scroll_offset, after.scroll_offset);
        assert_eq!(before.latest_command_id, after.latest_command_id);
        assert!(after.search.is_none());
    }

    #[tokio::test]
    async fn status_filters_use_reported_codes_and_preserve_order_and_metadata() {
        let (registry, _session) = pane(concat!(
            "\x1b]133;D;1\x07",
            "\x1b]133;D\x07",
            "\x1b]133;D;0\x07",
            "\x1b]133;D;9\x07",
        ));
        let legacy = json!({"verb":"list-commands","pane":23});
        let request: Request = serde_json::from_value(legacy.clone()).unwrap();
        assert_eq!(serde_json::to_value(request).unwrap(), legacy);
        let all = execute(&registry, legacy).await.unwrap();
        for (status, ids) in [
            ("all", vec![4, 3, 2, 1]),
            ("failed", vec![4, 1]),
            ("succeeded", vec![3]),
            ("unknown", vec![2]),
        ] {
            let list = execute(
                &registry,
                json!({"verb":"list-commands","pane":23,"status":status}),
            )
            .await
            .unwrap();
            assert_eq!(list["pane"], all["pane"]);
            assert_eq!(list["connection_generation"], all["connection_generation"]);
            assert_eq!(list["latest_id"], 4);
            let entries = all["commands"].as_array().unwrap();
            let expected: Vec<_> = ids.into_iter().map(|id: usize| &entries[4 - id]).collect();
            assert_eq!(list["commands"], json!(expected));
        }
        assert!(CommandStatus::Failed.matches(Some(-1)));
        assert!(
            execute(
                &registry,
                json!({"verb":"list-commands","pane":23,"status":"typo"})
            )
            .await
            .is_err()
        );
    }

    #[tokio::test]
    async fn metadata_only_listing_and_exact_output_from_read_only_background_pane() {
        let (registry, _session) = pane(concat!(
            "\x1b]7;file://loopback/old%20folder\x07",
            "\x1b]133;B\x07echo 雪\n\x1b]133;C\x07  雪 \"x\"\n\n  end",
            "\x1b]7;file://loopback/new\x07\x1b]133;D;7\x07",
            "\x1b]633;C\x07\x1b]633;D\x07", // available empty output and unknown exit code
            "\x1b]133;D;1\x07",             // no C marker for this output
        ));
        let target = registry.pane(23).unwrap();
        let before = Registry::capture(&target).await.unwrap().0;
        let list = execute(&registry, json!({"verb":"list-commands","pane":23}))
            .await
            .unwrap();
        let generation = before.connection_generation;
        let first = before.command_history[0].timing;
        let second = before.command_history[1].timing;
        let third = before.command_history[2].timing;
        for timing in [first, second] {
            assert!(timing.started_unix_ms.is_some());
            assert!(timing.duration_ms.is_some());
            assert!(timing.finished_unix_ms > 0);
        }
        assert!(third.started_unix_ms.is_none());
        assert!(third.duration_ms.is_none());
        assert!(third.finished_unix_ms > 0);
        assert_eq!(
            list,
            json!({
                "pane":23,"connection_generation":generation,"latest_id":3,
                "commands":[
                    {"id":3,"command":null,"reported_directory":null,"exit_code":1,"output_available":false,
                     "started_unix_ms":null,"finished_unix_ms":third.finished_unix_ms,"duration_ms":null},
                    {"id":2,"command":null,"reported_directory":"file://loopback/new","exit_code":null,"output_available":true,
                     "started_unix_ms":second.started_unix_ms,"finished_unix_ms":second.finished_unix_ms,"duration_ms":second.duration_ms},
                    {"id":1,"command":"echo 雪","reported_directory":"file://loopback/old%20folder","exit_code":7,"output_available":true,
                     "started_unix_ms":first.started_unix_ms,"finished_unix_ms":first.finished_unix_ms,"duration_ms":first.duration_ms}
                ]
            })
        );
        for (id, command, directory, code, output, error) in [
            (
                1,
                Some("echo 雪"),
                Some("file://loopback/old%20folder"),
                Some(7),
                Some("  雪 \"x\"\r\n\r\n  end"),
                None,
            ),
            (2, None, Some("file://loopback/new"), None, Some(""), None),
            (
                3,
                None,
                None,
                Some(1),
                None,
                Some("No command output marker"),
            ),
        ] {
            let timing = [first, second, third][id - 1];
            let result = execute(
                &registry,
                json!({"verb":"get-command","pane":23,"id":id,"connection_generation":generation}),
            )
            .await
            .unwrap();
            assert_eq!(
                result,
                json!({"pane":23,"id":id,"connection_generation":generation,
                "command":command,"reported_directory":directory,"exit_code":code,"output":output,"output_error":error,
                "started_unix_ms":timing.started_unix_ms,"finished_unix_ms":timing.finished_unix_ms,"duration_ms":timing.duration_ms})
            );
        }
        let after = Registry::capture(&target).await.unwrap().0;
        assert_eq!(before.generation, after.generation);
        assert!(before.same_presentation(&after));
        let pane = registry.pane(23).unwrap();
        assert!(pane.read_only && !pane.active && !pane.visible);
    }

    #[tokio::test]
    async fn output_export_preserves_bytes_keeps_existing_files_and_reports_unavailable_output() {
        let (registry, _session) = pane(concat!(
            "\x1b]133;C\x07雪\r\n\r\nend\x1b]133;D;7\x07",
            "\x1b]133;C\x07\x1b]133;D;0\x07",
            "\x1b]133;D;1\x07",
        ));
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("captured output.txt");
        let get = |id, overwrite| {
            json!({
                "verb":"get-command","pane":23,"id":id,"connection_generation":0,
                "output_file":{"path":path,"overwrite":overwrite}
            })
        };
        let bytes = "雪\r\n\r\nend".as_bytes();
        let saved = execute(&registry, get(1, false)).await.unwrap();
        assert_eq!(saved["id"], 1);
        assert_eq!(saved["exit_code"], 7);
        assert!(saved["output"].is_null());
        assert_eq!(
            saved["output_file"],
            json!({"path":path,"bytes":bytes.len()})
        );
        assert_eq!(std::fs::read(&path).unwrap(), bytes);

        assert!(execute(&registry, get(2, false)).await.is_err());
        assert!(
            execute(&registry, get(3, true))
                .await
                .unwrap_err()
                .to_string()
                .contains("output is unavailable")
        );
        assert_eq!(std::fs::read(&path).unwrap(), bytes);

        let empty = execute(&registry, get(2, true)).await.unwrap();
        assert_eq!(empty["output_file"]["bytes"], 0);
        assert!(std::fs::read(&path).unwrap().is_empty());
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);

        let relative = json!({
            "verb":"wait-command","pane":23,"after_id":3,"connection_generation":0,
            "output_file":{"path":"relative.txt"}
        });
        assert!(
            execute(&registry, relative)
                .await
                .unwrap_err()
                .to_string()
                .contains("path must be absolute")
        );
    }

    #[tokio::test]
    async fn wait_returns_the_first_new_record_and_detects_an_evicted_cursor_gap() {
        let (registry, _session) = pane(&"\x1b]133;C\x07\x1b]133;D;9\x07".repeat(65));
        let request = |after_id| {
            json!({
                "verb":"wait-command","pane":23,"connection_generation":0,
                "after_id":after_id,"timeout_seconds":1
            })
        };
        let first = execute(&registry, request(1)).await.unwrap();
        assert_eq!(first["id"], 2);
        assert_eq!(first["exit_code"], 9);
        assert_eq!(
            execute(&registry, request(0))
                .await
                .unwrap_err()
                .to_string(),
            "command history is no longer retained immediately after ID 0; get a new cursor with list-commands"
        );
        assert!(
            execute(&registry, request(66))
                .await
                .unwrap_err()
                .to_string()
                .contains("ahead of this pane")
        );
    }

    #[tokio::test]
    async fn matching_advances_past_seen_nonmatches_but_rejects_an_unseen_gap() {
        let (registry, session) = pane(concat!(
            "\x1b]133;B\x07build  Ω\r\n\x1b]133;C\x07\x1b]133;D;0\x07",
            "\x1b]133;B\x07Build Ω\r\n\x1b]133;C\x07\x1b]133;D;0\x07",
            "\x1b]133;C\x07\x1b]133;D;0\x07",
        ));
        let target = registry.pane(23).unwrap();
        let (frame, _) = Registry::capture(&target).await.unwrap();
        let mut cursor = 0;
        let text = Some("Build  Ω");
        assert!(
            matching_command(&frame, &mut cursor, text)
                .unwrap()
                .is_none()
        );
        assert_eq!(cursor, 3);
        session.input.send(Command::SetReadOnly(false)).unwrap();
        let mut more = "\x1b]133;C\x07\x1b]133;D;0\x07".repeat(63);
        more.push_str("\x1b]133;B\x07Build  Ω\r\n\x1b]133;C\x07\x1b]133;D;7\x07");
        session.input.send(Command::Paste(more)).unwrap();
        let (frame, _) = Registry::capture(&target).await.unwrap();
        assert_eq!(frame.command_history.front().unwrap().id, cursor + 1);
        let matched = matching_command(&frame, &mut cursor, text)
            .unwrap()
            .unwrap();
        assert_eq!(matched.id, 67);
        assert_eq!(matched.exit_code, Some(7));

        let mut stale_cursor = 2;
        let error = matching_command(&frame, &mut stale_cursor, text).unwrap_err();
        assert!(error.to_string().contains("no longer retained"));
    }

    #[tokio::test]
    async fn reset_keeps_the_latest_id_for_new_waiters() {
        let (registry, session) = pane("\x1b]133;D;0\x07\x1bc");
        let list = execute(&registry, json!({"verb":"list-commands","pane":23}))
            .await
            .unwrap();
        assert_eq!(list["commands"], json!([]));
        assert_eq!(list["latest_id"], 1);
        let request = |after_id| {
            json!({
                "verb":"wait-command","pane":23,"connection_generation":0,
                "after_id":after_id,"timeout_seconds":1
            })
        };
        assert!(
            execute(&registry, request(0))
                .await
                .unwrap_err()
                .to_string()
                .contains("no longer retained")
        );
        session.input.send(Command::SetReadOnly(false)).unwrap();
        session
            .input
            .send(Command::Paste("\x1b]633;C\x07\x1b]633;D;7\x07".into()))
            .unwrap();
        let entry = execute(&registry, request(1)).await.unwrap();
        assert_eq!(entry["id"], 2);
        assert_eq!(entry["exit_code"], 7);
    }

    #[tokio::test]
    async fn only_retained_ids_are_readable_and_a_stale_generation_never_resolves() {
        let (registry, _session) = pane(&"\x1b]133;C\x07\x1b]133;D;0\x07".repeat(65));
        let list = execute(&registry, json!({"verb":"list-commands","pane":23}))
            .await
            .unwrap();
        let commands = list["commands"].as_array().unwrap();
        assert_eq!(commands.len(), 64);
        assert_eq!(commands.first().unwrap()["id"], 65);
        assert_eq!(commands.last().unwrap()["id"], 2);
        let generation = list["connection_generation"].as_u64().unwrap();
        for id in [1, 66] {
            let error = execute(
                &registry,
                json!({"verb":"get-command","pane":23,"id":id,"connection_generation":generation}),
            )
            .await
            .unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains(&format!("command {id} is not retained"))
            );
        }
        let error = execute(
            &registry,
            json!({"verb":"get-command","pane":23,"id":65,"connection_generation":generation + 1}),
        )
        .await
        .unwrap_err();
        assert!(error.to_string().contains("connection generation changed"));
        let error = execute(&registry, json!({"verb":"get-command","pane":23,"id":65}))
            .await
            .unwrap_err();
        assert!(error.to_string().contains("missing field"));
        assert!(
            execute(&registry, json!({"verb":"list-commands","pane":27}))
                .await
                .unwrap_err()
                .to_string()
                .contains("unknown pane 27")
        );
    }
}
