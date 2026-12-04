use super::{Header, Report};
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
    fs::File,
    io::{BufReader, Seek, SeekFrom},
    num::NonZeroUsize,
    path::PathBuf,
    sync::Arc,
};

mod markdown;

#[derive(Serialize)]
pub struct Correlation {
    pub anchor: Anchor,
    pub sources: Vec<CorrelatedSource>,
}

#[derive(Serialize)]
pub struct Anchor {
    pub entry: NonZeroUsize,
    pub file_index: usize,
    pub line: NonZeroUsize,
    pub timestamp: String,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bookmark_label: Option<String>,
    #[serde(skip)]
    pub instant: DateTime<Utc>,
}

#[derive(Serialize)]
pub struct CorrelatedSource {
    pub file_index: usize,
    pub path: PathBuf,
    pub endpoint: Option<String>,
    pub source: Option<String>,
    #[serde(flatten)]
    pub outcome: Outcome,
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Outcome {
    Matched {
        line: usize,
        timestamp: String,
        delta_ms: i64,
        text: String,
        shortened: bool,
        #[serde(skip)]
        original: Box<OriginalEntry>,
    },
    NoEntry {
        latest_timestamp: Option<String>,
    },
    Unavailable {
        error: String,
    },
}

pub struct OriginalEntry {
    pub file: Arc<File>,
    pub header: Header,
    pub instant: DateTime<Utc>,
}

impl Correlation {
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
    ) -> Result<Correlation> {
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
            text: hit.text.clone(),
            bookmark_label: hit.bookmark_label.clone(),
            instant: requested,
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
                path: source.path.clone(),
                endpoint: source.endpoint.clone(),
                source: source.source.clone(),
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
                    original: Box::new(OriginalEntry {
                        file: Arc::new(reader.into_inner()),
                        header,
                        instant: timestamp,
                    }),
                }
            }
            ExcerptLookup::NoEntry { latest } => Outcome::NoEntry {
                latest_timestamp: latest.map(local_time),
            },
        })
    }
}
