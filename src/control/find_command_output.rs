//! Search a committed copy of the pane's retained shell captures without
//! running a new command or moving the interactive Find cursor.
use super::*;

const PAGE_BYTES: usize = 256 * 1024;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FindCommandOutput {
    pub pane: u64,
    pub pattern: String,
    #[serde(default)]
    pub regex: bool,
    #[serde(default)]
    pub match_case: bool,
    #[serde(default)]
    pub status: CommandStatus,
    pub connection_generation: Option<u64>,
    pub id: Option<u64>,
    #[serde(default)]
    pub offset: usize,
    pub limit: Option<usize>,
}

impl FindCommandOutput {
    pub fn validate(&self) -> Result<()> {
        ensure!(self.pane > 0, "provide a positive --pane ID");
        ensure!(!self.pattern.is_empty(), "search text is empty");
        ensure!(
            self.pattern.len() <= crate::search::MAX_QUERY_BYTES,
            "search text exceeds {} UTF-8 bytes",
            crate::search::MAX_QUERY_BYTES
        );
        ensure!(
            !self.pattern.contains(['\r', '\n']),
            "search one line at a time"
        );
        ensure!(self.id != Some(0), "provide a positive --id");
        ensure!(
            self.id.is_none() || self.connection_generation.is_some(),
            "--id requires --connection-generation from list-commands"
        );
        ensure!(
            (1..=64).contains(&self.limit.unwrap_or(32)),
            "--limit must be between 1 and 64"
        );
        Ok(())
    }

    fn scan(&self, frame: &Snapshot) -> Result<Value> {
        let pattern = if self.regex {
            self.pattern.clone()
        } else {
            regex::escape(&self.pattern)
        };
        let matcher = crate::search::compile_regex(&pattern, self.match_case)
            .map_err(|error| anyhow::anyhow!("invalid regular expression: {error}"))?;
        let mut matches = Vec::new();
        let mut unavailable = Vec::new();
        let mut searched = 0;
        let mut matched_commands = 0;
        let mut total = 0;
        let mut bytes = 0;
        let mut full = false;
        for entry in frame.command_history.iter().rev() {
            if self.id.is_some_and(|id| id != entry.id) || !self.status.matches(entry.exit_code) {
                continue;
            }
            let Ok(text) = &entry.output else {
                unavailable.push(entry.id);
                continue;
            };
            searched += 1;
            let before = total;
            for (index, line) in text.lines().enumerate() {
                if !matcher.is_match(line) {
                    continue;
                }
                total += 1;
                if total <= self.offset || full {
                    continue;
                }
                if bytes + line.len() > PAGE_BYTES {
                    // Never skip an oversized line and advance the paging cursor past it.
                    ensure!(
                        !matches.is_empty(),
                        "matching line {} of command {} exceeds 256 KiB. Use get-command to save the full output",
                        index + 1,
                        entry.id
                    );
                    full = true;
                    continue;
                }
                bytes += line.len();
                matches.push(json!({
                    "id":entry.id, "exit_code":entry.exit_code, "line":index + 1, "text":line,
                }));
                full = matches.len() == self.limit.unwrap_or(32);
            }
            if total > before {
                matched_commands += 1;
            }
        }
        let next = self.offset.saturating_add(matches.len());
        Ok(json!({
            "pane":self.pane,
            "connection_generation":frame.connection_generation,
            "latest_id":frame.latest_command_id,
            "searched_commands":searched,
            "matched_commands":matched_commands,
            "unavailable_ids":unavailable,
            "total":total,
            "offset":self.offset,
            "next_offset":(next < total).then_some(next),
            "matches":matches,
        }))
    }
}

impl Registry {
    pub(super) async fn find_command_output(&self, query: FindCommandOutput) -> Result<Value> {
        query.validate()?;
        let (frame, _) = Self::capture(&self.pane(query.pane)?).await?;
        if let Some(generation) = query.connection_generation {
            command_history::check_generation(&frame, query.pane, generation)?;
        }
        if let Some(id) = query.id {
            ensure!(
                frame.command_history.iter().any(|c| c.id == id),
                "command {id} is not retained in pane {}",
                query.pane
            );
        }
        tokio::task::spawn_blocking(move || query.scan(&frame)).await?
    }
}
