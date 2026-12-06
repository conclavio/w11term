use std::collections::BTreeMap;

use anyhow::{Context, Result};
use chrono::DateTime;
use w11term::ssh::health::group::watch::evidence::ComparedHostHistory;

use super::GridLength;

const NANOS_PER_SECOND: i128 = 1_000_000_000;

pub(super) struct Timeline {
    pub columns: Vec<GridLength>,
    pub positions: [Vec<usize>; 2],
    pub slots: Vec<Slot>,
}

pub(super) struct Slot {
    offset: i128,
    occurrence: usize,
    repeated: bool,
    pub column: usize,
    pub rounds: [Option<usize>; 2],
}

impl Timeline {
    pub fn new([before, after]: [&ComparedHostHistory; 2]) -> Result<Self> {
        let offsets = |side: &ComparedHostHistory| {
            elapsed_offsets(side.rounds.iter().map(|round| round.completed_at()))
        };
        Ok(Self::from_offsets([offsets(before)?, offsets(after)?]))
    }

    fn from_offsets(offsets: [Vec<i128>; 2]) -> Self {
        let mut positions = offsets.each_ref().map(|side| vec![0; side.len()]);
        let mut by_time = BTreeMap::<i128, Vec<[Option<usize>; 2]>>::new();
        for (side, offsets) in offsets.into_iter().enumerate() {
            let mut occurrences = BTreeMap::<i128, usize>::new();
            for (round, offset) in offsets.into_iter().enumerate() {
                let occurrence = occurrences.entry(offset).or_default();
                let entries = by_time.entry(offset).or_default();
                if *occurrence == entries.len() {
                    entries.push([None; 2]);
                }
                entries[*occurrence][side] = Some(round);
                *occurrence += 1;
            }
        }

        let columns = if by_time.len() > 1 {
            let times: Vec<_> = by_time.keys().copied().collect();
            let span = (times[times.len() - 1] - times[0]) as f64;
            let gaps = times
                .windows(2)
                .map(|gap| GridLength::Star((gap[1] - gap[0]) as f64 / span));
            [GridLength::Pixel(4.0)]
                .into_iter()
                .chain(gaps)
                .chain([GridLength::Pixel(4.0)])
                .collect()
        } else {
            vec![GridLength::Star(1.0), GridLength::Star(1.0)]
        };
        let mut slots = Vec::new();
        for (index, (offset, entries)) in by_time.into_iter().enumerate() {
            let column = index + 1;
            let repeated = entries.len() > 1;
            for (occurrence, rounds) in entries.into_iter().enumerate() {
                for (side, round) in rounds.into_iter().enumerate() {
                    if let Some(round) = round {
                        positions[side][round] = column;
                    }
                }
                slots.push(Slot {
                    offset,
                    occurrence,
                    repeated,
                    column,
                    rounds,
                });
            }
        }
        Self {
            columns,
            positions,
            slots,
        }
    }

    pub fn slot_for(&self, side: usize, round: usize) -> Option<usize> {
        self.slots
            .iter()
            .position(|slot| slot.rounds[side] == Some(round))
    }

    pub fn range(&self) -> Option<String> {
        let start = self.slots.first()?.offset;
        let end = self.slots.last()?.offset;
        Some(if start == end {
            offset_label(start)
        } else {
            format!("{} to {}", offset_label(start), offset_label(end))
        })
    }
}

impl Slot {
    pub fn label(&self) -> String {
        let label = offset_label(self.offset);
        if self.repeated {
            format!("{label} · Reading {}", self.occurrence + 1)
        } else {
            label
        }
    }
}

fn elapsed_offsets<'a>(timestamps: impl Iterator<Item = &'a str>) -> Result<Vec<i128>> {
    let mut start = None;
    timestamps
        .map(|value| {
            let time = DateTime::parse_from_rfc3339(value)
                .context("Invalid saved watch round completion time")?;
            let instant = i128::from(time.timestamp()) * NANOS_PER_SECOND
                + i128::from(time.timestamp_subsec_nanos());
            Ok(instant - *start.get_or_insert(instant))
        })
        .collect()
}

fn offset_label(offset: i128) -> String {
    let sign = match offset.cmp(&0) {
        std::cmp::Ordering::Less => "−",
        std::cmp::Ordering::Equal => "",
        std::cmp::Ordering::Greater => "+",
    };
    let magnitude = offset.abs();
    let seconds = magnitude / NANOS_PER_SECOND;
    let nanos = magnitude % NANOS_PER_SECOND;
    if nanos == 0 {
        return format!("{sign}{seconds} s");
    }
    let fraction = format!("{nanos:09}");
    format!("{sign}{seconds}.{} s", fraction.trim_end_matches('0'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elapsed_time_across_a_daylight_saving_change_uses_absolute_instants() {
        let offsets = elapsed_offsets(
            ["2026-11-01T01:59:58-07:00", "2026-11-01T01:00:02.5-08:00"].into_iter(),
        )
        .unwrap();
        assert_eq!(offsets, [0, 4_500_000_000]);
        assert_eq!(offset_label(offsets[1]), "+4.5 s");
    }

    #[test]
    fn aligns_only_exact_times_and_spaces_samples_by_elapsed_duration() {
        let timeline = Timeline::from_offsets([vec![0, 4], vec![0, 12]]);
        assert_eq!(timeline.positions, [vec![1, 2], vec![1, 3]]);
        assert_eq!(timeline.slots[0].rounds, [Some(0), Some(0)]);
        assert_eq!(timeline.slots[1].rounds, [Some(1), None]);
        assert_eq!(timeline.slots[2].rounds, [None, Some(1)]);
        assert_eq!(timeline.slot_for(1, 1), Some(2));
        assert!(matches!(
            &timeline.columns[..],
            [GridLength::Pixel(_), GridLength::Star(first), GridLength::Star(second), GridLength::Pixel(_)]
                if (first * 2.0 - second).abs() < f64::EPSILON
        ));
    }

    #[test]
    fn keeps_duplicate_instants_and_clock_regressions_selectable() {
        let timeline = Timeline::from_offsets([vec![0, -NANOS_PER_SECOND, 0], vec![0]]);
        assert_eq!(timeline.positions, [vec![2, 1, 2], vec![2]]);
        assert_eq!(timeline.range().as_deref(), Some("−1 s to 0 s"));
        assert_eq!(timeline.slots[0].rounds, [Some(1), None]);
        assert_eq!(timeline.slots[1].rounds, [Some(0), Some(0)]);
        assert_eq!(timeline.slots[2].rounds, [Some(2), None]);
        assert_eq!(timeline.slots[1].label(), "0 s · Reading 1");
        assert_eq!(timeline.slots[2].label(), "0 s · Reading 2");
    }
}
