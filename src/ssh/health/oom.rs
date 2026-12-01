use super::LogRange;
use chrono::{DateTime, FixedOffset};
use std::num::NonZeroU64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OomIncrease {
    pub kills: NonZeroU64,
    pub from: DateTime<FixedOffset>,
    pub observed_at: DateTime<FixedOffset>,
}

impl OomIncrease {
    pub fn observe(
        delta: Option<u64>,
        [previous_start, previous_finish]: [DateTime<FixedOffset>; 2],
        [start, finish]: [DateTime<FixedOffset>; 2],
    ) -> Option<Self> {
        if previous_finish < previous_start || start < previous_finish || finish < start {
            return None;
        }
        let increase = Self {
            kills: NonZeroU64::new(delta?)?,
            from: previous_start,
            observed_at: finish,
        };
        increase.range().map(|_| increase)
    }

    pub fn range(self) -> Option<LogRange> {
        if self.observed_at < self.from {
            return None;
        }
        // The kernel counter was read after the earlier probe was sent.
        let from = DateTime::from_timestamp(self.from.timestamp(), 0)?;
        let before = DateTime::from_timestamp(self.observed_at.timestamp().checked_add(1)?, 0)?;
        LogRange::new(from, before).ok()
    }

    pub fn combine(self, next: Self) -> Option<Self> {
        Some(Self {
            kills: self.kills.checked_add(next.kills.get())?,
            from: self.from.min(next.from),
            observed_at: self.observed_at.max(next.observed_at),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combines_only_detected_increases_and_keeps_both_probe_boundaries() {
        let at = |text| DateTime::parse_from_rfc3339(text).unwrap();
        let before = [
            at("2026-11-01T01:59:58.250-07:00"),
            at("2026-11-01T01:59:59.750-07:00"),
        ];
        let sample = [
            at("2026-11-01T01:00:00.500-08:00"),
            at("2026-11-01T01:00:01.250-08:00"),
        ];
        let next = [
            at("2026-11-01T01:00:01.500-08:00"),
            at("2026-11-01T01:00:02.500-08:00"),
        ];
        assert!(OomIncrease::observe(None, before, sample).is_none());
        assert!(OomIncrease::observe(Some(0), before, sample).is_none());
        assert!(OomIncrease::observe(Some(1), sample, before).is_none());
        let first = OomIncrease::observe(Some(2), before, sample).unwrap();
        let second = OomIncrease::observe(Some(3), sample, next).unwrap();
        let total = first.combine(second).unwrap();
        assert_eq!(total.kills.get(), 5);
        assert_eq!(total.from, before[0]);
        assert_eq!(total.observed_at, next[1]);
        let (from, before) = total.range().unwrap().bounds();
        assert_eq!(from.to_rfc3339(), "2026-11-01T08:59:58+00:00");
        assert_eq!(before.to_rfc3339(), "2026-11-01T09:00:03+00:00");
    }
}
