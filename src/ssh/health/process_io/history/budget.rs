use super::{Coverage, HISTORY_SLOTS};
use crate::ssh::health::saved::Outcome;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct PeakSummary {
    pub measured_buckets: usize,
    pub peak_bytes_per_second: Option<u64>,
}

impl From<&Coverage<'_>> for PeakSummary {
    fn from(coverage: &Coverage<'_>) -> Self {
        Self {
            measured_buckets: coverage.measured_buckets,
            peak_bytes_per_second: coverage.peak.as_ref().map(|peak| peak.bytes_per_second),
        }
    }
}

pub struct Check {
    pub observed_increase: Option<u64>,
    pub outcome: Outcome,
}

pub fn check_peak([before, after]: [PeakSummary; 2], limit: u64, min_samples: usize) -> Check {
    let observed_increase = before
        .peak_bytes_per_second
        .zip(after.peak_bytes_per_second)
        .map(|(before, after)| after.saturating_sub(before));
    let enough_samples = (1..=HISTORY_SLOTS).contains(&min_samples)
        && before.measured_buckets.min(after.measured_buckets) >= min_samples;
    let outcome = match observed_increase {
        Some(increase) if enough_samples && increase > limit => Outcome::Exceeded,
        Some(_) if enough_samples => Outcome::Passed,
        _ => Outcome::Inconclusive,
    };
    Check {
        observed_increase,
        outcome,
    }
}

pub fn combined_outcome(outcomes: impl IntoIterator<Item = Outcome>) -> Outcome {
    let mut outcomes = outcomes.into_iter();
    let Some(first) = outcomes.next() else {
        return Outcome::Inconclusive;
    };
    outcomes.fold(first, |total, outcome| match (total, outcome) {
        (Outcome::Exceeded, _) | (_, Outcome::Exceeded) => Outcome::Exceeded,
        (Outcome::Inconclusive, _) | (_, Outcome::Inconclusive) => Outcome::Inconclusive,
        _ => Outcome::Passed,
    })
}
