//! Compare immutable, generation-bound shell captures without requesting
//! new output or including the command or its text in the control response.
use super::*;
use crate::events::CommandLink;
use crate::sftp::{comparison_lines, first_text_difference};
use wezterm_term::CompletedCommand;

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum CommandOutputReference {
    Previous,
    PreviousSuccess,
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

fn compare(
    before: Capture,
    after: Capture,
    ignore_endings: bool,
    save: Option<PathBuf>,
) -> Result<Value> {
    let left = before.output()?;
    let right = after.output()?;
    let first = first_text_difference(left, right, ignore_endings);
    let same_exit = before.entry.exit_code == after.entry.exit_code;
    let mut report = json!({
        "matches": first.is_none() && same_exit,
        "output_matches": first.is_none(),
        "exit_codes_match": same_exit,
        "first_difference": first,
        "ignore_line_endings": ignore_endings,
        "before": before.summary(left),
        "after": after.summary(right),
    });
    if let Some(path) = save {
        crate::ssh::triage::diagnostic_destination(&path, "command comparison")?;
        let archive = crate::sftp::ComparisonArchive::command_output(
            (before.pane, before.generation, &before.entry),
            (after.pane, after.generation, &after.entry),
        )?;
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
                Capture {
                    pane: other,
                    generation: connection_generation,
                    entry,
                }
            }
            kind => {
                let success = matches!(kind, CommandOutputReference::PreviousSuccess);
                let entry = frame
                    .previous_command_run(selected, success)
                    .cloned()
                    .context(if success {
                        "No previous successful run with the same command and directory is retained"
                    } else {
                        "No previous run with the same command and directory is retained"
                    })?;
                Capture {
                    pane,
                    generation,
                    entry,
                }
            }
        };
        tokio::task::spawn_blocking(move || {
            compare(
                before,
                after,
                query.ignore_line_endings,
                query.save_comparison,
            )
        })
        .await?
    }
}
