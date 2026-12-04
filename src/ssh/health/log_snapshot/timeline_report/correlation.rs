use super::Report;
use crate::{
    sftp::TransferCancel,
    ssh::health::log_snapshot::{
        search::local_time,
        time_lookup::{ExcerptLookup, find_excerpt},
    },
};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::{
    io::{BufReader, Seek, SeekFrom},
    num::NonZeroUsize,
    path::Path,
};

#[derive(Serialize)]
pub struct Correlation<'a> {
    anchor: Anchor<'a>,
    sources: Vec<CorrelatedSource<'a>>,
}

#[derive(Serialize)]
struct Anchor<'a> {
    entry: NonZeroUsize,
    file_index: usize,
    line: NonZeroUsize,
    timestamp: String,
    text: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    bookmark_label: Option<&'a str>,
}

#[derive(Serialize)]
struct CorrelatedSource<'a> {
    file_index: usize,
    path: &'a Path,
    endpoint: Option<&'a str>,
    source: Option<&'a str>,
    #[serde(flatten)]
    outcome: Outcome,
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum Outcome {
    Matched {
        line: usize,
        timestamp: String,
        delta_ms: i64,
        text: String,
        shortened: bool,
    },
    NoEntry {
        latest_timestamp: Option<String>,
    },
    Unavailable {
        error: String,
    },
}

impl Correlation<'_> {
    pub fn has_unavailable_sources(&self) -> bool {
        self.sources
            .iter()
            .any(|source| matches!(source.outcome, Outcome::Unavailable { .. }))
    }
}

impl Report {
    /// Look up a displayed entry's timestamp in each saved source, in source order.
    pub fn correlate_entry(
        &self,
        entry: NonZeroUsize,
        cancel: &TransferCancel,
    ) -> Result<Correlation<'_>> {
        let hit = (entry.get() - 1)
            .checked_sub(self.entry_offset)
            .and_then(|index| self.timeline.get(index))
            .with_context(|| format!("Timeline entry {entry} is not in this saved report"))?;
        let requested = DateTime::parse_from_rfc3339(
            hit.timestamp
                .as_deref()
                .context("The selected timeline entry has no timestamp")?,
        )
        .context("The selected timeline entry has an invalid timestamp")?
        .to_utc();
        let anchor = Anchor {
            entry,
            file_index: hit.file_index,
            line: hit.line,
            timestamp: local_time(requested),
            text: &hit.text,
            bookmark_label: hit.bookmark_label.as_deref(),
        };
        let mut sources = Vec::with_capacity(self.files.len());
        for (file_index, source) in self.files.iter().enumerate() {
            ensure!(
                !cancel.is_cancelled(),
                "Timeline source lookup was canceled"
            );
            let outcome = if let Some(error) = &source.error {
                Outcome::Unavailable {
                    error: error.clone(),
                }
            } else {
                self.correlate_source(file_index, requested, cancel)
                    .unwrap_or_else(|error| Outcome::Unavailable {
                        error: format!("{error:#}"),
                    })
            };
            sources.push(CorrelatedSource {
                file_index,
                path: &source.path,
                endpoint: source.endpoint.as_deref(),
                source: source.source.as_deref(),
                outcome,
            });
        }
        ensure!(
            !cancel.is_cancelled(),
            "Timeline source lookup was canceled"
        );
        Ok(Correlation { anchor, sources })
    }

    fn correlate_source(
        &self,
        index: usize,
        requested: DateTime<Utc>,
        cancel: &TransferCancel,
    ) -> Result<Outcome> {
        let (file, header) = self.open_verified_source(index, cancel)?;
        let mut reader = BufReader::new(file);
        reader.seek(SeekFrom::Start(header.body_offset))?;
        Ok(match find_excerpt(&mut reader, requested, cancel)? {
            ExcerptLookup::Found {
                index,
                timestamp,
                text,
                shortened,
            } => {
                let line = header
                    .dropped
                    .checked_add(index)
                    .and_then(|line| line.checked_add(1))
                    .context("The matching snapshot line number is out of range")?;
                Outcome::Matched {
                    line,
                    timestamp: local_time(timestamp),
                    delta_ms: (timestamp - requested).num_milliseconds(),
                    text,
                    shortened,
                }
            }
            ExcerptLookup::NoEntry { latest } => Outcome::NoEntry {
                latest_timestamp: latest.map(local_time),
            },
        })
    }
}
