use super::*;
use crate::search::{PaneSearchQuery, SearchOptions};
use tokio::{task::JoinSet, time::Instant};

const PARALLEL_PANES: usize = 4;
const PANE_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug)]
pub enum FindResults {
    Summary,
    Occurrence(usize),
    Page { offset: usize, limit: usize },
}

impl FindResults {
    pub fn from_flags(
        all_panes: bool,
        occurrence: Option<usize>,
        offset: Option<usize>,
        limit: Option<usize>,
        context: Option<usize>,
    ) -> Result<Self> {
        if let Some(lines) = context {
            ensure!(!all_panes, "--context requires a single --pane");
            ensure!(lines <= 50, "--context must be between 0 and 50");
        }
        if let Some(limit) = limit {
            // A page may contain many 16 KiB excerpts. Bound the whole reply,
            // regardless of the number of live panes.
            ensure!(!all_panes, "--limit requires a single --pane");
            ensure!(
                occurrence.is_none(),
                "choose either --occurrence or --limit"
            );
            let offset = offset.unwrap_or(0);
            crate::search::match_page(offset, limit).map_err(anyhow::Error::msg)?;
            return Ok(Self::Page { offset, limit });
        }
        ensure!(offset.is_none(), "--offset requires --limit");
        if let Some(number) = occurrence {
            crate::search::validate_occurrence(number).map_err(anyhow::Error::msg)?;
            return Ok(Self::Occurrence(number));
        }
        Ok(Self::Summary)
    }
}

impl Registry {
    pub(super) async fn find_text(
        &self,
        pattern: String,
        pane: Option<u64>,
        options: SearchOptions,
        results: FindResults,
        newest_first: bool,
        context: Option<usize>,
    ) -> Result<Value> {
        let all_panes = pane.is_none();
        ensure!(!pattern.is_empty(), "search text is empty");
        ensure!(
            pattern.len() <= crate::search::MAX_QUERY_BYTES,
            "search text exceeds {} UTF-8 bytes",
            crate::search::MAX_QUERY_BYTES
        );
        let query = PaneSearchQuery::with_options(pattern, options)
            .map_err(|error| anyhow::anyhow!("invalid regular expression: {error}"))?
            .with_newest_first(newest_first)
            .with_context(context);
        let query = match results {
            FindResults::Summary => query,
            FindResults::Occurrence(number) => {
                query.with_occurrence(number).map_err(anyhow::Error::msg)?
            }
            FindResults::Page { offset, limit } => {
                query.with_page(offset, limit).map_err(anyhow::Error::msg)?
            }
        };
        // A move between windows keeps the session sender and its pane ID.
        // Report the window and tab at the instant the search was requested.
        let mut targets = self.listing();
        if let Some(id) = pane {
            targets.retain(|(_, target)| target.id == id);
            ensure!(!targets.is_empty(), "unknown pane {id}");
        }
        let mut workers = JoinSet::new();
        let mut rows = BTreeMap::new();
        let deadline = Instant::now() + TIMEOUT;
        let mut targets = targets.into_iter();
        loop {
            // Long-running panes may complete in any order. Limit concurrent
            // scans while allowing ready siblings to make progress.
            for (window_id, target) in targets.by_ref().take(PARALLEL_PANES - workers.len()) {
                let query = query.clone();
                let pane_deadline = if all_panes {
                    deadline.min(Instant::now() + PANE_TIMEOUT)
                } else {
                    deadline
                };
                workers.spawn(async move {
                    let result =
                        search_pane(&target, query, options.regex, results, pane_deadline).await;
                    (window_id, target, result)
                });
            }
            let Some(worker) = workers.join_next().await else {
                break;
            };
            let (window_id, target, result) = worker.context("scrollback search task failed")?;
            let mut row = match result {
                Ok(row) => row,
                Err(error) if pane.is_some() => return Err(error),
                Err(error) => json!({"error": error.to_string()}),
            };
            row["pane"] = json!(target.id);
            row["tab_id"] = json!(target.tab_id);
            row["window_id"] = json!(window_id);
            if newest_first {
                row["newest_first"] = true.into();
            }
            rows.insert(target.id, row);
        }
        let result = json!({"panes": rows.into_values().collect::<Vec<_>>()});
        if context.is_some() {
            // Include JSON escaping, repeated matches and the reply envelope.
            ensure!(
                serde_json::to_vec(&result)?.len() + 128 <= MAX_LINE,
                "Search response exceeds 2 MiB. Reduce --context or --limit."
            );
        }
        Ok(result)
    }
}

async fn search_pane(
    target: &Pane,
    query: PaneSearchQuery,
    regex: bool,
    results: FindResults,
    deadline: Instant,
) -> Result<Value> {
    ensure!(Instant::now() < deadline, "scrollback search timed out");
    let (reply, response) = oneshot::channel();
    target
        .input
        .send(Command::SearchPreview { query, reply })
        .context("pane is closed")?;
    let preview = tokio::time::timeout_at(deadline, response)
        .await
        .context("scrollback search timed out")?
        .context("pane closed during scrollback search")?;
    ensure!(
        !preview.updating,
        "terminal is updating a synchronized frame; search again after it finishes"
    );
    let first = preview.first.map(|(excerpt, anchor)| {
        let start = anchor.start();
        json!({"row": start.row, "column": start.col, "excerpt": excerpt})
    });
    let mut result =
        json!({"count": preview.total, "truncated": preview.truncated, "first": first});
    if regex {
        result["incomplete"] = preview.incomplete.into();
    }
    if let Some(context) = preview.context {
        result["context"] = serde_json::to_value(context.map_err(anyhow::Error::msg)?)?;
    }
    let describe = |(excerpt, anchor): (String, crate::search::PaneSearchAnchor)| {
        let start = anchor.start();
        let text = anchor.excerpt_match().and_then(|span| excerpt.get(span));
        json!({"number":anchor.index() + 1, "row":start.row, "column":start.col, "excerpt":excerpt, "match":text})
    };
    match results {
        FindResults::Summary => {}
        FindResults::Occurrence(_) => {
            result["occurrence"] = preview.occurrence.map_or(Value::Null, describe);
        }
        FindResults::Page { offset, .. } => {
            let next = offset + preview.matches.len();
            result["matches"] = Value::Array(preview.matches.into_iter().map(describe).collect());
            result["next_offset"] = json!((next < preview.total).then_some(next));
        }
    }
    Ok(result)
}
