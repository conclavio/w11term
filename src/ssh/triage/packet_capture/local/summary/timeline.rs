use serde::Serialize;
use std::{
    cmp::Reverse,
    collections::BTreeMap,
    mem,
    ops::{Range, RangeInclusive},
};

const MIN_BUCKET_NS: i128 = 1_000;
pub(in crate::ssh::triage::packet_capture::local) const MAX_BUCKETS: i128 = 64;

#[derive(Clone, Copy, Default, Serialize)]
pub struct Bucket {
    pub packets: u32,
    pub captured_bytes: u64,
}

/// The selected bins include both endpoints. File times exclude the end.
/// Empty gaps inside the observed span are valid selections with zero packets.
pub struct Selection {
    pub bins: RangeInclusive<usize>,
    pub bounds: Range<i128>,
    pub totals: Bucket,
}

pub struct Timeline {
    width: i128,
    bins: BTreeMap<i128, Bucket>,
}

pub(in crate::ssh::triage::packet_capture::local) struct RelativeTimeline {
    pub origin_unix_ns: i128,
    pub timeline: Timeline,
}

impl RelativeTimeline {
    pub(super) fn new(origin_unix_ns: i128) -> Self {
        Self {
            origin_unix_ns,
            timeline: Timeline::default(),
        }
    }

    pub(super) fn record(&mut self, timestamp: i128, captured: u32) {
        self.timeline
            .record(timestamp - self.origin_unix_ns, captured);
    }
}

impl Default for Timeline {
    fn default() -> Self {
        Self {
            width: MIN_BUCKET_NS,
            bins: BTreeMap::new(),
        }
    }
}

impl Timeline {
    pub(super) fn record(&mut self, timestamp: i128, captured: u32) {
        let mut index = timestamp.div_euclid(self.width);
        if let Some((&first, _)) = self.bins.first_key_value() {
            let mut first = first;
            let mut last = *self.bins.last_key_value().unwrap().0;
            let mut multiplier = 1;
            // Align groups to the same origin as the previous width so existing
            // packet and byte counts can move exactly into the larger bins.
            while last.max(index) - first.min(index) >= MAX_BUCKETS {
                multiplier *= 2;
                self.width *= 2;
                first = first.div_euclid(2);
                last = last.div_euclid(2);
                index = index.div_euclid(2);
            }
            if multiplier != 1 {
                for (index, bucket) in mem::take(&mut self.bins) {
                    let aggregate = self.bins.entry(index.div_euclid(multiplier)).or_default();
                    aggregate.packets += bucket.packets;
                    aggregate.captured_bytes += bucket.captured_bytes;
                }
            }
        }
        let bucket = self.bins.entry(index).or_default();
        bucket.packets += 1;
        bucket.captured_bytes += u64::from(captured);
    }

    pub fn start_unix_ns(&self) -> Option<i128> {
        self.bins
            .first_key_value()
            .map(|(&index, _)| index * self.width)
    }

    pub fn bucket_width_ns(&self) -> u128 {
        self.width as u128
    }

    pub fn peak(&self) -> Option<(usize, Bucket)> {
        let (&first, _) = self.bins.first_key_value()?;
        self.bins
            .iter()
            .max_by_key(|&(&index, bucket)| (bucket.packets, Reverse(index)))
            .map(|(&index, &bucket)| ((index - first) as usize, bucket))
    }

    pub fn selection(&self, selected: Option<RangeInclusive<usize>>) -> Option<Selection> {
        let bins = match selected {
            Some(bins) => bins,
            None => {
                let (peak, _) = self.peak()?;
                peak..=peak
            }
        };
        let (&origin, _) = self.bins.first_key_value()?;
        let start = origin.checked_add(*bins.start() as i128)?;
        let last = origin.checked_add(*bins.end() as i128)?;
        if bins.is_empty() || last > *self.bins.last_key_value()?.0 {
            return None;
        }
        let bounds =
            start.checked_mul(self.width)?..last.checked_add(1)?.checked_mul(self.width)?;
        let mut totals = Bucket::default();
        for (_, count) in self.bins.range(start..=last) {
            totals.packets += count.packets;
            totals.captured_bytes += count.captured_bytes;
        }
        Some(Selection {
            bins,
            bounds,
            totals,
        })
    }

    pub fn selected_interval(&self, selected: Option<usize>) -> Option<Range<i128>> {
        let bucket = selected.or_else(|| self.peak().map(|(index, _)| index))?;
        self.occupied_interval(bucket)
    }

    pub fn occupied_interval(&self, bucket: usize) -> Option<Range<i128>> {
        let (&first, _) = self.bins.first_key_value()?;
        let index = first.checked_add(i128::try_from(bucket).ok()?)?;
        self.bins.get(&index)?;
        let start = index * self.width;
        Some(start..start + self.width)
    }

    pub fn buckets(&self) -> impl Iterator<Item = Bucket> + '_ {
        let first = self.bins.first_key_value().map_or(0, |(&index, _)| index);
        let last = self.bins.last_key_value().map_or(-1, |(&index, _)| index);
        (first..=last).map(|index| self.bins.get(&index).copied().unwrap_or_default())
    }

    pub(in crate::ssh::triage::packet_capture::local) fn occupied(
        &self,
    ) -> impl Iterator<Item = (i128, Bucket)> + '_ {
        self.bins
            .iter()
            .map(|(&index, &bucket)| (index * self.width, bucket))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_uses_file_times_including_gaps_and_an_exclusive_end() {
        let mut timeline = Timeline::default();
        assert!(timeline.selection(None).is_none());
        timeline.record(-1, 8);
        timeline.record(1_000, 4);
        timeline.record(1_999, 32);
        timeline.record(2_000, 64);
        assert_eq!(timeline.selection(None).unwrap().bins, 2..=2);
        let selected = timeline.selection(Some(0..=2)).unwrap();
        assert_eq!(selected.bounds, -1_000..2_000);
        assert_eq!(
            (selected.totals.packets, selected.totals.captured_bytes),
            (3, 44)
        );
        let empty = timeline.selection(Some(1..=1)).unwrap();
        assert_eq!(empty.bounds, 0..1_000);
        assert_eq!(empty.totals.packets, 0);
        assert!(
            timeline
                .selection(Some(RangeInclusive::new(2, 0)))
                .is_none()
        );
        assert!(timeline.selection(Some(1..=usize::MAX)).is_none());
    }

    #[test]
    fn widening_keeps_signed_bin_boundaries_empty_intervals_and_exact_totals() {
        let mut timeline = Timeline::default();
        timeline.record(4_000, 7);
        timeline.record(-1, 2);
        timeline.record(-129_000, 3);
        timeline.record(5_500, 5);
        let buckets: Vec<_> = timeline.buckets().collect();
        assert_eq!(timeline.start_unix_ns(), Some(-132_000));
        assert_eq!(timeline.bucket_width_ns(), 4_000);
        assert_eq!(buckets.len(), 35);
        assert_eq!(buckets[0].captured_bytes, 3);
        assert_eq!(buckets[1].packets, 0);
        assert_eq!(buckets[32].captured_bytes, 2);
        assert_eq!(buckets[33].packets, 0);
        assert_eq!((buckets[34].packets, buckets[34].captured_bytes), (2, 12));
        assert_eq!(buckets.iter().map(|bucket| bucket.packets).sum::<u32>(), 4);
        assert_eq!(
            buckets
                .iter()
                .map(|bucket| bucket.captured_bytes)
                .sum::<u64>(),
            17
        );
        assert_eq!(timeline.occupied_interval(32), Some(-4_000..0));
        assert_eq!(timeline.occupied_interval(33), None);
        assert_eq!(timeline.occupied_interval(34), Some(4_000..8_000));
        assert_eq!(timeline.occupied_interval(35), None);
        assert_eq!(timeline.peak().map(|(index, _)| index), Some(34));
        assert_eq!(timeline.selected_interval(Some(32)), Some(-4_000..0));
        assert_eq!(timeline.selected_interval(None), Some(4_000..8_000));
        assert_eq!(timeline.selected_interval(Some(33)), None);
    }
}
