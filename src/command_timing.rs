//! Client-observed shell marker durations, in reference then selected order.

/// Wall clocks can change and old captures can lack a start marker. Only use
/// the monotonic intervals recorded by the terminal, including a measured zero.
pub fn delta_ms([before, after]: [Option<u64>; 2]) -> Option<i64> {
    (i128::from(after?) - i128::from(before?)).try_into().ok()
}

/// Add an optional timing check to a completed text and status comparison.
/// Faster runs have zero increase, even when the reference is under 1 ms.
pub fn apply_limit(result: &mut serde_json::Value, times: [Option<u64>; 2], maximum_ms: u64) {
    let increase = match times {
        [Some(before), Some(after)] => Some(after.saturating_sub(before)),
        _ => None,
    };
    let outcome = match increase {
        Some(ms) if ms <= maximum_ms => "passed",
        Some(_) => "exceeded",
        None => "inconclusive",
    };
    result["duration_check"] = serde_json::json!({
        "maximum_increase_ms": maximum_ms,
        "increase_ms": increase,
        "outcome": outcome,
    });
    if outcome != "passed" {
        result["matches"] = false.into();
    }
}

/// Successful, timed runs strictly before the selected command. The nearest
/// sample is an actual capture, even when the median falls between two times.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RunBaseline {
    pub count: usize,
    pub twice_median_ms: u128,
    pub nearest_id: u64,
    pub fastest_id: u64,
    pub slowest_id: u64,
}

/// Which actual capture to use when comparing with earlier timed successes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RunChoice {
    NearestMedian,
    Fastest,
    Slowest,
}

impl RunBaseline {
    pub fn capture_id(self, choice: RunChoice) -> u64 {
        match choice {
            RunChoice::NearestMedian => self.nearest_id,
            RunChoice::Fastest => self.fastest_id,
            RunChoice::Slowest => self.slowest_id,
        }
    }

    pub fn from_earlier(
        samples: impl Iterator<Item = (u64, Option<i32>, Option<u64>)>,
    ) -> Option<Self> {
        let mut timed: Vec<_> = samples
            .filter_map(|(id, status, elapsed)| match (status, elapsed) {
                (Some(0), Some(ms)) => Some((ms, id)),
                _ => None,
            })
            .collect();
        let count = timed.len();
        if count == 0 {
            return None;
        }
        timed.sort_unstable();
        let twice_median_ms = u128::from(timed[(count - 1) / 2].0) + u128::from(timed[count / 2].0);
        // Break every tie by newest capture. A zero measurement is real.
        let nearest_id = timed
            .iter()
            .min_by_key(|&&(ms, id)| {
                (
                    (u128::from(ms) * 2).abs_diff(twice_median_ms),
                    std::cmp::Reverse(id),
                )
            })?
            .1;
        let fastest_id = timed
            .iter()
            .min_by_key(|&&(ms, id)| (ms, std::cmp::Reverse(id)))?
            .1;
        let slowest_id = timed.last()?.1;
        Some(Self {
            count,
            twice_median_ms,
            nearest_id,
            fastest_id,
            slowest_id,
        })
    }

    pub fn twice_delta_ms(self, selected_ms: u64) -> i128 {
        // The sum of two u64 samples always fits in i128.
        i128::from(selected_ms) * 2 - self.twice_median_ms as i128
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_run_baseline_prefers_the_newest_real_sample_when_distances_tie() {
        let samples = [
            (8, Some(0), Some(0)),
            (6, Some(0), Some(3)),
            (4, Some(0), Some(0)),
            (9, Some(1), Some(10)),
            (7, Some(0), Some(3)),
            (10, None, Some(2)),
            (11, Some(0), None),
        ];
        let b = RunBaseline::from_earlier(samples.into_iter()).unwrap();
        assert_eq!(
            b,
            RunBaseline {
                count: 4,
                twice_median_ms: 3,
                nearest_id: 8,
                fastest_id: 8,
                slowest_id: 7
            }
        );
        assert_eq!(b.twice_delta_ms(0), -3);
        assert_eq!(b.twice_delta_ms(2), 1);
        let odd = RunBaseline::from_earlier(
            [
                (3, Some(0), Some(100)),
                (1, Some(0), Some(7)),
                (2, Some(0), Some(6)),
            ]
            .into_iter(),
        )
        .unwrap();
        assert_eq!(odd.capture_id(RunChoice::NearestMedian), 1);
        assert_eq!(odd.capture_id(RunChoice::Fastest), 2);
        assert_eq!(odd.capture_id(RunChoice::Slowest), 3);
        assert_eq!(odd.twice_median_ms, 14);
        assert!(
            RunBaseline::from_earlier([(1, Some(2), Some(2)), (2, Some(0), None)].into_iter())
                .is_none()
        );
    }

    #[test]
    fn command_duration_delta_is_signed_and_requires_both_readings() {
        assert_eq!(delta_ms([Some(4), Some(10)]), Some(6));
        assert_eq!(delta_ms([Some(10), Some(4)]), Some(-6));
        assert_eq!(delta_ms([Some(0); 2]), Some(0));
        assert_eq!(delta_ms([Some(i64::MAX as u64), Some(0)]), Some(-i64::MAX));
        assert_eq!(delta_ms([Some(0), Some(u64::MAX)]), None);
        assert_eq!(delta_ms([None, Some(0)]), None);
        assert_eq!(delta_ms([Some(4), None]), None);
    }
}
