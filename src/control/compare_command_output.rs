//! Compare immutable, generation-bound shell captures without requesting
//! new output or including the command or its text in the control response.
use super::*;
use crate::events::CommandLink;
use crate::sftp::{ComparisonArchive, PaneTextSide, TextComparison, comparison_lines};
use wezterm_term::CompletedCommand;

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum CommandOutputReference {
    Previous,
    PreviousSuccess,
    TimedRun {
        choice: crate::command_timing::RunChoice,
    },
    File {
        path: PathBuf,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_exit_code: Option<i32>,
    },
    Comparison {
        path: PathBuf,
        side: PaneTextSide,
    },
    Capture {
        pane: NonZeroU64,
        connection_generation: u64,
        id: NonZeroU64,
    },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandOutputComparison {
    pub pane: NonZeroU64,
    pub connection_generation: u64,
    pub id: NonZeroU64,
    pub against: CommandOutputReference,
    #[serde(default)]
    pub ignore_line_endings: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ignore_timestamps: bool,
    #[serde(default)]
    pub output_only: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_duration_increase_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub save_comparison: Option<PathBuf>,
}

struct Capture {
    pane: u64,
    generation: u64,
    entry: Arc<CompletedCommand>,
}

impl Capture {
    fn output(&self) -> Result<&str> {
        self.entry.output.as_deref().map_err(|error| {
            anyhow::anyhow!(
                "command {} in pane {} has unavailable output: {error}",
                self.entry.id,
                self.pane
            )
        })
    }

    fn summary(&self, text: &str) -> Value {
        json!({
            "pane": self.pane, "connection_generation": self.generation, "id": self.entry.id,
            "exit_code": self.entry.exit_code, "duration_ms": self.entry.timing.duration_ms,
            "finished_unix_ms": self.entry.timing.finished_unix_ms,
            "bytes": text.len(), "lines": comparison_lines(text).count(),
        })
    }
}

enum Reference {
    Live(Capture),
    Saved(ComparisonArchive, PaneTextSide),
    File(String, Option<i32>),
}

fn compare(
    before: Reference,
    after: Capture,
    options: TextComparison,
    output_only: bool,
    max_duration_increase_ms: Option<u64>,
    save: Option<PathBuf>,
) -> Result<Value> {
    let right = after.output()?;
    let (left, details, same_exit, elapsed) = match &before {
        Reference::File(text, code) => {
            let details = json!({
                "kind": "file", "exit_code": code, "duration_ms": null,
                "bytes": text.len(), "lines": comparison_lines(text).count(),
            });
            (
                text.as_str(),
                details,
                code.map(|expected| Some(expected) == after.entry.exit_code),
                None,
            )
        }
        Reference::Live(capture) => {
            let text = capture.output()?;
            (
                text,
                capture.summary(text),
                Some(capture.entry.exit_code == after.entry.exit_code),
                capture.entry.timing.duration_ms,
            )
        }
        Reference::Saved(pair, side) => {
            let (text, code) = pair.command_side(*side)?;
            let same_exit = pair
                .command_exit_codes()
                .map(|_| code == after.entry.exit_code);
            ensure!(
                output_only || same_exit.is_some(),
                "This comparison has no recorded exit codes. Use --output-only to compare text alone"
            );
            let elapsed = pair.command_duration_ms(*side);
            let details = json!({
                "kind": "comparison", "side": side, "exit_code": code, "duration_ms": elapsed,
                "bytes": text.len(), "lines": comparison_lines(text).count(),
            });
            (text, details, same_exit, elapsed)
        }
    };
    let first = options.first_difference(left, right);
    let durations = [elapsed, after.entry.timing.duration_ms];
    let mut report = json!({
        "matches": first.is_none() && (output_only || same_exit == Some(true)),
        "output_matches": first.is_none(),
        "exit_codes_match": same_exit,
        "exit_codes_compared": !output_only,
        "duration_delta_ms": crate::command_timing::delta_ms(durations),
        "first_difference": first,
        "ignore_line_endings": options.ignore_line_endings,
        "ignore_timestamps": options.ignore_timestamps,
        "exact_output_matches": left == right,
        "before": details,
        "after": after.summary(right),
    });
    if let Some(maximum) = max_duration_increase_ms {
        crate::command_timing::apply_limit(&mut report, durations, maximum);
    }
    if let Some(path) = save {
        crate::ssh::triage::diagnostic_destination(&path, "command comparison")?;
        let current = (after.pane, after.generation, after.entry.as_ref());
        let archive = match before {
            Reference::Live(capture) => ComparisonArchive::command_output(
                (capture.pane, capture.generation, &capture.entry),
                current,
            )?,
            Reference::Saved(pair, side) => pair.compare_with_command(side, current)?,
            Reference::File(text, code) => {
                ComparisonArchive::command_with_file(text, code, current)?
            }
        };
        archive.save_new(&path)?;
        report["saved_comparison"] = json!(path);
    }
    Ok(report)
}

impl Registry {
    pub(super) async fn compare_command_output(
        &self,
        query: CommandOutputComparison,
    ) -> Result<Value> {
        let pane = query.pane.get();
        let generation = query.connection_generation;
        let selected = CommandLink {
            generation,
            id: query.id.get(),
        };
        let (frame, _) = Self::capture(&self.pane(pane)?).await?;
        command_history::check_generation(&frame, pane, generation)?;
        let resolve = |link: CommandLink| -> Result<Arc<CompletedCommand>> {
            frame
                .command_for_link(link)
                .cloned()
                .with_context(|| format!("command {} is not retained in pane {pane}", link.id))
        };
        let after = Capture {
            pane,
            generation,
            entry: resolve(selected)?,
        };
        // Same-pane comparisons use one committed snapshot, even if the
        // selected command is about to roll out of the history ring.
        let before = match query.against {
            CommandOutputReference::File {
                path,
                expected_exit_code,
            } => {
                ensure!(
                    query.max_duration_increase_ms.is_none(),
                    "A local text file has no command duration"
                );
                ensure!(
                    path.is_absolute(),
                    "The reference file path must be absolute"
                );
                ensure!(
                    query.output_only != expected_exit_code.is_some(),
                    "For a file reference choose either --output-only or --expect-exit-code"
                );
                let text = tokio::task::spawn_blocking(move || {
                    crate::sftp::local_preview_text(&path, &crate::sftp::TransferCancel::default())
                })
                .await??;
                Reference::File(text, expected_exit_code)
            }
            CommandOutputReference::Comparison { path, side } => {
                ensure!(path.is_absolute(), "The comparison path must be absolute");
                let pair =
                    tokio::task::spawn_blocking(move || ComparisonArchive::open(&path)).await??;
                Reference::Saved(pair, side)
            }
            CommandOutputReference::Capture {
                pane: other,
                connection_generation,
                id,
            } => {
                let other = other.get();
                let entry = if other == pane {
                    command_history::check_generation(&frame, pane, connection_generation)?;
                    ensure!(id != query.id, "choose two different captures");
                    resolve(CommandLink {
                        generation,
                        id: id.get(),
                    })?
                } else {
                    self.retained_command(other, id.get(), connection_generation)
                        .await?
                };
                Reference::Live(Capture {
                    pane: other,
                    generation: connection_generation,
                    entry,
                })
            }
            CommandOutputReference::TimedRun { choice } => {
                // Resolve on the selected frame. Unavailable output must fail
                // the comparison rather than silently selecting another run.
                let baseline = frame.command_run_baseline(selected).context(
                    "No earlier timed successful run with the same command and directory is retained",
                )?;
                Reference::Live(Capture {
                    pane,
                    generation,
                    entry: resolve(CommandLink {
                        generation,
                        id: baseline.capture_id(choice),
                    })?,
                })
            }
            kind @ (CommandOutputReference::Previous | CommandOutputReference::PreviousSuccess) => {
                let success = matches!(kind, CommandOutputReference::PreviousSuccess);
                let entry = frame
                    .previous_command_run(selected, success)
                    .cloned()
                    .context(if success {
                        "No previous successful run with the same command and directory is retained"
                    } else {
                        "No previous run with the same command and directory is retained"
                    })?;
                Reference::Live(Capture {
                    pane,
                    generation,
                    entry,
                })
            }
        };
        tokio::task::spawn_blocking(move || {
            compare(
                before,
                after,
                TextComparison {
                    ignore_line_endings: query.ignore_line_endings,
                    ignore_timestamps: query.ignore_timestamps,
                },
                query.output_only,
                query.max_duration_increase_ms,
                query.save_comparison,
            )
        })
        .await?
    }
}
