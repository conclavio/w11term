use crate::ssh::health::{LogRange, saved::Outcome};
use anyhow::{Result, ensure};
use chrono::{DateTime, TimeZone};
use serde::{Deserialize, Serialize};
use std::time::Duration;

pub mod evidence;

pub const DEFAULT_SAMPLES: u64 = 12;
pub const DEFAULT_INTERVAL_SECONDS: u64 = 5;
pub const DEFAULT_CONNECTION_WAIT_SECONDS: u64 = 120;
pub const MAX_CONNECTION_WAIT_SECONDS: u64 = 3600;
const MAX_SAMPLES: u64 = 60;
const MAX_INTERVAL_SECONDS: u64 = 60;
const MAX_JOURNAL_WINDOW_SECONDS: u64 = 900;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "u64", into = "u64")]
pub struct JournalWindow(u64);

impl JournalWindow {
    pub fn range(self, time: DateTime<impl TimeZone>) -> Option<LogRange> {
        LogRange::centered_on(time, self.0)
    }

    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

impl Default for JournalWindow {
    fn default() -> Self {
        Self(300)
    }
}

impl TryFrom<u64> for JournalWindow {
    type Error = anyhow::Error;

    fn try_from(seconds: u64) -> Result<Self> {
        ensure!(
            (1..=MAX_JOURNAL_WINDOW_SECONDS).contains(&seconds),
            "A watch journal window must be from 1 to {MAX_JOURNAL_WINDOW_SECONDS} seconds"
        );
        Ok(Self(seconds))
    }
}

impl From<JournalWindow> for u64 {
    fn from(window: JournalWindow) -> Self {
        window.0
    }
}

pub fn validate_connection_wait(seconds: u64) -> Result<Duration> {
    ensure!(
        (1..=MAX_CONNECTION_WAIT_SECONDS).contains(&seconds),
        "SSH Health connection wait must be from 1 to {MAX_CONNECTION_WAIT_SECONDS} seconds"
    );
    Ok(Duration::from_secs(seconds))
}

#[derive(Clone, Copy)]
pub struct Schedule {
    samples: u64,
    interval: Duration,
}

impl Schedule {
    pub fn new(samples: u64, interval_seconds: u64) -> Result<Self> {
        ensure!(
            (2..=MAX_SAMPLES).contains(&samples),
            "Sample count must be from 2 to {MAX_SAMPLES}"
        );
        ensure!(
            (1..=MAX_INTERVAL_SECONDS).contains(&interval_seconds),
            "Interval must be from 1 to {MAX_INTERVAL_SECONDS} seconds"
        );
        Ok(Self {
            samples,
            interval: Duration::from_secs(interval_seconds),
        })
    }

    pub fn samples(self) -> u64 {
        self.samples
    }

    pub fn interval(self) -> Duration {
        self.interval
    }
}

pub struct Progress {
    pub schedule: Schedule,
    pub completed: u64,
    pub outcome: Outcome,
}

impl Progress {
    pub fn new(schedule: Schedule) -> Self {
        Self {
            schedule,
            completed: 0,
            outcome: Outcome::Passed,
        }
    }

    pub fn record(&mut self, outcome: Outcome) -> bool {
        self.completed += 1;
        if outcome == Outcome::Exceeded || self.outcome == Outcome::Passed {
            self.outcome = outcome;
        }
        self.outcome == Outcome::Exceeded || self.completed >= self.schedule.samples()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_narrow_journal_window_keeps_boundary_seconds_distinct() -> Result<()> {
        let completion = DateTime::parse_from_rfc3339("2026-11-01T01:30:00.950-07:00")?;
        let next = completion + chrono::TimeDelta::seconds(1);
        let window = JournalWindow::try_from(1)?;
        let a = window.range(completion).unwrap();
        let b = window.range(next).unwrap();
        assert_eq!(a.bounds().0.timestamp(), completion.timestamp());
        assert_eq!(a.bounds().1, b.bounds().0);
        assert!(!a.overlaps(b));
        let odd = JournalWindow::try_from(7)?.range(completion).unwrap();
        assert_eq!(odd.bounds().0.timestamp(), completion.timestamp() - 3);
        assert_eq!(odd.bounds().1.timestamp(), completion.timestamp() + 4);
        assert!(odd.overlaps(b));
        assert_eq!(
            JournalWindow::default().range(completion),
            LogRange::around_sample(completion)
        );
        assert!(serde_json::from_str::<JournalWindow>("0").is_err());
        assert!(serde_json::from_str::<JournalWindow>("901").is_err());
        Ok(())
    }

    #[test]
    fn gaps_persist_through_later_passes_and_a_breach_settles_early() {
        let schedule = Schedule::new(3, 1).unwrap();
        let mut progress = Progress::new(schedule);
        assert!(!progress.record(Outcome::Inconclusive));
        assert!(!progress.record(Outcome::Passed));
        assert!(progress.record(Outcome::Passed));
        assert!(progress.outcome == Outcome::Inconclusive);

        let mut progress = Progress::new(schedule);
        assert!(!progress.record(Outcome::Inconclusive));
        assert!(progress.record(Outcome::Exceeded));
        assert_eq!(progress.completed, 2);
        assert!(progress.outcome == Outcome::Exceeded);
    }
}
