use super::{PageRead, disk, log_text};
use crate::app::log_index::MatchLines;
use anyhow::{Context, Result, ensure};
use std::sync::Arc;
use w11term::{sftp::TransferCancel, ssh::health::log_snapshot::comparison::Row};

#[derive(Clone)]
enum Lookup {
    Pair,
    Unindexed {
        message: Arc<str>,
        grouping: Option<Arc<str>>,
    },
    Indexed(Arc<MatchLines>),
}

/// File positions are zero-based within the retained part of one source.
#[derive(Clone)]
pub struct Position {
    first: usize,
    last: usize,
    pub(super) line: usize,
    pub(super) ordinal: usize,
    pub(super) total: usize,
    lookup: Lookup,
}

impl Position {
    pub(in crate::app::health) fn new(
        row: &Row,
        side: usize,
        dropped: usize,
        grouping: Option<&str>,
        at_end: bool,
    ) -> Option<Self> {
        let total = row.occurrences.count[side];
        if total < 2 {
            return None;
        }
        let offset = dropped.checked_add(1)?;
        let first = row.occurrences.first[side].checked_sub(offset)?;
        let last = row.occurrences.last[side].checked_sub(offset)?;
        Some(Self {
            first,
            last,
            line: if at_end { last } else { first },
            ordinal: if at_end { total } else { 1 },
            total,
            lookup: if total == 2 {
                Lookup::Pair
            } else {
                Lookup::Unindexed {
                    message: Arc::from(row.message.as_str()),
                    grouping: grouping.map(Arc::from),
                }
            },
        })
    }

    pub(super) fn can_step(&self, forward: bool) -> bool {
        if forward {
            self.ordinal < self.total
        } else {
            self.ordinal > 1
        }
    }

    pub(super) fn step(
        mut self,
        disk: &disk::Snapshot,
        forward: bool,
        cancel: &TransferCancel,
    ) -> Result<PageRead> {
        ensure!(self.can_step(forward), "No further occurrence");
        if let Lookup::Unindexed { message, grouping } = &self.lookup {
            let lines =
                disk.occurrences(self.first..=self.last, message, grouping.as_deref(), cancel)?;
            ensure!(
                lines.len() == self.total
                    && lines.contains(self.first)
                    && lines.contains(self.last),
                "The log no longer matches the comparison"
            );
            self.lookup = Lookup::Indexed(Arc::new(lines));
        }
        self.line = match &self.lookup {
            Lookup::Pair => {
                if forward {
                    self.last
                } else {
                    self.first
                }
            }
            Lookup::Indexed(lines) => lines
                .adjacent(self.line, forward)
                .context("The compared entry is unavailable")?,
            Lookup::Unindexed { .. } => unreachable!(),
        };
        self.ordinal = if forward {
            self.ordinal + 1
        } else {
            self.ordinal - 1
        };
        let page = disk.page(self.line.saturating_sub(log_text::LINE_CONTEXT), cancel)?;
        Ok(PageRead::Occurrence(self, page))
    }
}
