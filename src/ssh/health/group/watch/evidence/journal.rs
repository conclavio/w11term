use super::{Evidence, WatchDocument, comparison::ArchiveSide};
use crate::ssh::health::{LogRange, group::watch::JournalWindow, log_snapshot::WatchRound};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use std::num::NonZeroUsize;

pub(crate) struct JournalCapture {
    pub(crate) range: LogRange,
    pub(crate) round: WatchRound,
}

impl Evidence {
    pub fn journal_window(
        &self,
        side: ArchiveSide,
        number: usize,
        endpoint: &str,
        duration: JournalWindow,
    ) -> Result<LogRange> {
        self.journal_window_details(side, number, endpoint, duration)
            .map(|(range, _)| range)
    }

    pub(crate) fn journal_capture(
        &self,
        label: &str,
        side: ArchiveSide,
        number: NonZeroUsize,
        endpoint: &str,
        duration: JournalWindow,
    ) -> Result<JournalCapture> {
        let (range, completed_at) =
            self.journal_window_details(side, number.get(), endpoint, duration)?;
        Ok(JournalCapture {
            range,
            round: WatchRound::new(label, &self.document_sha256, number, completed_at),
        })
    }

    fn journal_window_details(
        &self,
        side: ArchiveSide,
        number: usize,
        endpoint: &str,
        duration: JournalWindow,
    ) -> Result<(LogRange, DateTime<Utc>)> {
        let label = side.label();
        let round = number
            .checked_sub(1)
            .and_then(|index| self.rounds.get(index))
            .with_context(|| format!("{label} round {number} was not recorded"))?;
        let matches = round
            .hosts()
            .iter()
            .filter(|host| host.matches_current_endpoint(endpoint))
            .count();
        ensure!(
            matches == 1,
            "{label} round {number} does not identify the selected SSH endpoint uniquely"
        );
        let completed = DateTime::parse_from_rfc3339(round.current_completed_at())
            .with_context(|| format!("Invalid completion time for {label} round {number}"))?;
        let range = duration
            .range(completed)
            .with_context(|| format!("Invalid journal window for {label} round {number}"))?;
        Ok((range, completed.to_utc()))
    }
}

impl WatchDocument {
    pub fn journal_provenance(&self, number: usize) -> Option<WatchRound> {
        let number = NonZeroUsize::new(number)?;
        let round = self.evidence.rounds.get(number.get() - 1)?;
        let completed_at = DateTime::parse_from_rfc3339(round.current_completed_at())
            .ok()?
            .to_utc();
        Some(WatchRound::new(
            &self.label,
            &self.evidence.document_sha256,
            number,
            completed_at,
        ))
    }

    pub(crate) fn journal_capture(
        &self,
        side: ArchiveSide,
        number: NonZeroUsize,
        endpoint: &str,
        duration: JournalWindow,
    ) -> Result<JournalCapture> {
        self.evidence
            .journal_capture(&self.label, side, number, endpoint, duration)
    }
}
