//! Bar heights share one scale. Peak navigation ranks the combined activity
//! in each interval, so bursts on both sides count even if neither bar is tallest.
use std::cmp::Reverse;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Metric {
    #[default]
    Packets,
    CapturedBytes,
}

impl Metric {
    pub(super) const ALL: [Self; 2] = [Self::Packets, Self::CapturedBytes];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Packets => "Packets",
            Self::CapturedBytes => "Captured bytes",
        }
    }

    pub(super) fn value(self, packets: u32, captured_bytes: u64) -> u64 {
        match self {
            Self::Packets => u64::from(packets),
            Self::CapturedBytes => captured_bytes,
        }
    }
}

pub(super) struct Series {
    pub bins: Vec<[Option<u64>; 2]>,
    pub ceiling: u64,
    pub peak: Option<usize>,
}

impl Series {
    pub fn new(bins: Vec<[Option<u64>; 2]>) -> Self {
        let ceiling = bins.iter().flatten().flatten().copied().max().unwrap_or(0);
        let peak = bins
            .iter()
            .enumerate()
            .map(|(index, row)| {
                (
                    row.iter().flatten().copied().map(u128::from).sum::<u128>(),
                    Reverse(index),
                )
            })
            .max()
            .filter(|(total, _)| *total > 0)
            .map(|(_, Reverse(index))| index);
        Self {
            bins,
            ceiling: ceiling.max(1),
            peak,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_largest_volume_can_differ_from_the_busiest_packet_interval() {
        let local = |metric: Metric| {
            Series::new(
                [(3, 60), (0, 0), (1, 400), (2, 400)]
                    .map(|(n, b)| [Some(metric.value(n, b)), None])
                    .to_vec(),
            )
        };
        let counts = local(Metric::Packets);
        assert_eq!((counts.peak, counts.ceiling), (Some(0), 3));
        let bytes = local(Metric::CapturedBytes);
        assert_eq!((bytes.peak, bytes.ceiling), (Some(2), 400));
        assert_eq!(bytes.bins[1], [Some(0), None]);
    }

    #[test]
    fn combined_peak_is_independent_of_shared_bar_scale_and_does_not_wrap() {
        let tall = Some(u64::MAX);
        let shorter = Some(u64::MAX - 1);
        let paired = Series::new(vec![[tall, None], [shorter, shorter], [shorter, shorter]]);
        assert_eq!((paired.peak, paired.ceiling), (Some(1), u64::MAX));
        let empty = Series::new(vec![[None, None], [Some(0), None]]);
        assert_eq!((empty.peak, empty.ceiling), (None, 1));
    }
}
