use super::{Evidence, comparison::ArchiveSide};
use crate::ssh::health::{LogRange, group::watch::JournalWindow};
use anyhow::{Context, Result, ensure};
use chrono::DateTime;

impl Evidence {
    pub fn journal_window(
        &self,
        side: ArchiveSide,
        number: usize,
        endpoint: &str,
        duration: JournalWindow,
    ) -> Result<LogRange> {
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
        duration
            .range(completed)
            .with_context(|| format!("Invalid journal window for {label} round {number}"))
    }
}
