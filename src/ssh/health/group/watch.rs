use crate::ssh::health::saved::Outcome;
use anyhow::{Result, ensure};
use std::time::Duration;

pub mod evidence;

pub const DEFAULT_SAMPLES: u64 = 12;
pub const DEFAULT_INTERVAL_SECONDS: u64 = 5;
pub const DEFAULT_CONNECTION_WAIT_SECONDS: u64 = 120;
pub const MAX_CONNECTION_WAIT_SECONDS: u64 = 3600;
const MAX_SAMPLES: u64 = 60;
const MAX_INTERVAL_SECONDS: u64 = 60;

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
