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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<usize>,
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
        ensure!(
            self.context.is_none_or(|n| n <= 50),
            "--context must be between 0 and 50"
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
        let mut selections = Vec::new();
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
            let mut selected = Vec::new();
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
                if self.context.is_some() {
                    selected.push(index);
                }
                matches.push(json!({
                    "id":entry.id, "exit_code":entry.exit_code, "line":index + 1, "text":line,
                }));
                full = matches.len() == self.limit.unwrap_or(32);
            }
            if !selected.is_empty() {
                selections.push((entry.id, text.as_str(), selected));
            }
            if total > before {
                matched_commands += 1;
            }
        }
        let next = self.offset.saturating_add(matches.len());
        let mut report = json!({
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
        });
        if let Some(radius) = self.context {
            // Page the hits first. Changing the radius cannot shift the
            // cursor or make the first match on the next page disappear.
            let mut context = Vec::new();
            let mut remaining = PAGE_BYTES - bytes;
            for (id, text, selected) in selections {
                add_context(&mut context, id, text, &selected, radius, &mut remaining)?;
            }
            report["context"] = Value::Array(context);
        }
        Ok(report)
    }
}

fn add_context(
    context: &mut Vec<Value>,
    id: u64,
    output: &str,
    selected: &[usize],
    radius: usize,
    remaining: &mut usize,
) -> Result<()> {
    // Walk one capture once. A dense search may match every line, but we
    // only keep the indices selected on this page and emit each row once.
    let mut lines = output.lines();
    let mut next = 0;
    for &hit in selected {
        let start = hit.saturating_sub(radius).max(next);
        let end = hit + radius + 1;
        for (index, text) in (start..end).zip(lines.by_ref().skip(start - next)) {
            *remaining = remaining
                .checked_sub(text.len())
                .context("Matches and context exceed 256 KiB. Reduce --context or --limit.")?;
            context.push(json!({
                "id":id, "line":index+1, "text":text, "selected":selected.binary_search(&index).is_ok(),
            }));
        }
        next = end;
    }
    Ok(())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_joins_overlaps_preserves_blanks_and_skips_gaps() {
        let mut rows = Vec::new();
        let mut remaining = 18;
        add_context(
            &mut rows,
            5,
            "one\r\n\r\ntwo\r\nend\r\nskip\r\n x \r\nlast",
            &[0, 2, 6],
            1,
            &mut remaining,
        )
        .unwrap();
        assert_eq!(
            rows,
            [
                json!({"id":5,"line":1,"text":"one","selected":true}),
                json!({"id":5,"line":2,"text":"","selected":false}),
                json!({"id":5,"line":3,"text":"two","selected":true}),
                json!({"id":5,"line":4,"text":"end","selected":false}),
                json!({"id":5,"line":6,"text":" x ","selected":false}),
                json!({"id":5,"line":7,"text":"last","selected":true}),
            ]
        );
        assert_eq!(remaining, 2);
        assert!(add_context(&mut rows, 4, "雪", &[0], 0, &mut remaining).is_err());
    }
}
