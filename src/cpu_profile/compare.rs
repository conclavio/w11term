use super::Profile;
use super::profile::{symbol_pattern, symbol_query};
use std::{
    cmp::{Ordering, Reverse},
    num::NonZeroUsize,
    path::PathBuf,
    sync::Arc,
};

mod call_paths;
mod export;
mod symbols;
pub use call_paths::{CallPathChange, CallPathComparison};
pub use symbols::{SymbolChange, SymbolComparison};

pub struct Comparison {
    profiles: [Arc<Profile>; 2],
    paths: [PathBuf; 2],
    totals: [u64; 2],
    changes: Vec<Change>,
    frame_changes: [Box<[Option<NonZeroUsize>]>; 2],
}

pub struct Change {
    frames: [Option<usize>; 2],
    counts: [u64; 2],
    delta: ShareDelta,
}

#[derive(Clone, Copy)]
struct ShareDelta {
    magnitude: u128,
    increased: bool,
}

impl ShareDelta {
    fn new([before, after]: [u64; 2], totals: [u64; 2]) -> Self {
        // Cross multiplication preserves equality and rank without rounding.
        let left = u128::from(before) * u128::from(totals[1]);
        let right = u128::from(after) * u128::from(totals[0]);
        Self {
            magnitude: left.abs_diff(right),
            increased: right > left,
        }
    }

    fn points(self, totals: [u64; 2]) -> f64 {
        let denominator = u128::from(totals[0]) * u128::from(totals[1]);
        let pp = 100.0 * (self.magnitude as f64 / denominator as f64);
        if self.increased || self.magnitude == 0 {
            pp
        } else {
            -pp
        }
    }

    fn label(self, totals: [u64; 2]) -> String {
        if self.magnitude == 0 {
            return "0.00 pp".into();
        }
        let points = self.points(totals);
        let sign = if self.increased { '+' } else { '-' };
        if points.abs() < 0.005 {
            format!("{sign}<0.01 pp")
        } else {
            format!("{points:+.2} pp")
        }
    }
}

impl Comparison {
    pub fn new(profiles: [Arc<Profile>; 2], paths: [PathBuf; 2]) -> Self {
        let totals = profiles.each_ref().map(|profile| profile.frame(0).samples);
        let mut changes = Vec::new();
        for frames in paired_frames(profiles.each_ref().map(Arc::as_ref)) {
            let counts = std::array::from_fn(|side| {
                frames[side].map_or(0, |id| profiles[side].frame(id).own_samples)
            });
            let delta = ShareDelta::new(counts, totals);
            if delta.magnitude != 0 {
                changes.push(Change {
                    frames,
                    counts,
                    delta,
                });
            }
        }
        changes.sort_unstable_by_key(|change| (Reverse(change.delta.magnitude), change.frames));
        let mut frame_changes = profiles
            .each_ref()
            .map(|profile| vec![None; profile.frame_count()].into_boxed_slice());
        for (index, change) in changes.iter().enumerate() {
            let change_id = NonZeroUsize::new(index + 1);
            for (side, frame) in change.frame_ids().into_iter().enumerate() {
                if let Some(frame) = frame {
                    frame_changes[side][frame] = change_id;
                }
            }
        }
        Self {
            profiles,
            paths,
            totals,
            changes,
            frame_changes,
        }
    }

    pub fn profiles(&self) -> &[Arc<Profile>; 2] {
        &self.profiles
    }

    pub fn paths(&self) -> &[PathBuf; 2] {
        &self.paths
    }

    pub fn totals(&self) -> [u64; 2] {
        self.totals
    }

    pub fn changes(&self) -> &[Change] {
        &self.changes
    }

    pub fn change_at_frame(&self, side: usize, frame: usize) -> Option<&Change> {
        let index = self.frame_changes.get(side)?.get(frame)?.as_ref()?.get() - 1;
        Some(&self.changes[index])
    }

    pub fn filter(self: &Arc<Self>, query: &str) -> FilteredComparison {
        let filter = symbol_query(query).to_owned();
        let (indices, matches_stacks) = match symbol_pattern(&filter) {
            None => ((0..self.changes.len()).collect(), true),
            Some(needle) => {
                let paths = self
                    .profiles
                    .each_ref()
                    .map(|profile| profile.matching_paths(&needle));
                let indices: Arc<[usize]> = self
                    .changes
                    .iter()
                    .enumerate()
                    .filter_map(|(index, change)| {
                        change
                            .frames
                            .iter()
                            .enumerate()
                            .any(|(side, id)| id.is_some_and(|id| paths[side][id]))
                            .then_some(index)
                    })
                    .collect();
                let matches_stacks =
                    !indices.is_empty() || paths.iter().any(|matched| matched.contains(&true));
                (indices, matches_stacks)
            }
        };
        FilteredComparison {
            comparison: self.clone(),
            indices,
            filter,
            matches_stacks,
        }
    }

    pub fn delta_points(&self, change: &Change) -> f64 {
        change.delta.points(self.totals)
    }

    pub fn delta(&self, change: &Change) -> String {
        change.delta.label(self.totals)
    }
}

/// Visits the union of caller paths in depth-first order, matching original names.
fn paired_frames(profiles: [&Profile; 2]) -> impl Iterator<Item = [Option<usize>; 2]> {
    let [before, after] = profiles;
    let mut pending = vec![[Some(0), Some(0)]];
    std::iter::from_fn(move || {
        let frames: [Option<usize>; 2] = pending.pop()?;
        let [mut left, mut right] = std::array::from_fn(|side| {
            frames[side]
                .map_or(&[][..], |id| profiles[side].row(id, 1))
                .iter()
                .rev()
                .copied()
                .peekable()
        });
        loop {
            // Push in reverse so each profile is visited in sample start order.
            let pair = match (left.peek(), right.peek()) {
                (Some(&a), Some(&b)) => match before.symbol(a).cmp(after.symbol(b)) {
                    Ordering::Greater => [left.next(), None],
                    Ordering::Equal => [left.next(), right.next()],
                    Ordering::Less => [None, right.next()],
                },
                (Some(_), None) => [left.next(), None],
                (None, Some(_)) => [None, right.next()],
                (None, None) => break,
            };
            pending.push(pair);
        }
        Some(frames)
    })
}

impl Change {
    pub fn counts(&self) -> [u64; 2] {
        self.counts
    }

    /// The terminal frame in each source tree, including paths with only descendant samples.
    pub fn frame_ids(&self) -> [Option<usize>; 2] {
        self.frames
    }

    pub fn stack_end<'a>(&self, comparison: &'a Comparison) -> (&'a Profile, usize) {
        if let Some(before) = self.frames[0] {
            (&comparison.profiles[0], before)
        } else {
            (
                &comparison.profiles[1],
                self.frames[1].expect("changed stack"),
            )
        }
    }

    fn stack_frames<'a>(&self, comparison: &'a Comparison) -> (&'a Profile, Vec<usize>) {
        let (profile, id) = self.stack_end(comparison);
        (profile, profile.call_path(id))
    }

    pub fn stack(&self, comparison: &Comparison) -> String {
        let (profile, id) = self.stack_end(comparison);
        profile.display_call_path(id, 32768)
    }
}

/// A selection tied to its source comparison, including every matching row.
#[derive(Clone)]
pub struct FilteredComparison {
    comparison: Arc<Comparison>,
    indices: Arc<[usize]>,
    filter: String,
    matches_stacks: bool,
}

impl FilteredComparison {
    pub fn comparison(&self) -> &Arc<Comparison> {
        &self.comparison
    }

    pub fn indices(&self) -> &[usize] {
        &self.indices
    }

    pub fn query(&self) -> &str {
        &self.filter
    }

    pub fn matches_query(&self, query: &str) -> bool {
        self.filter == symbol_query(query)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compare(before: &str, after: &str) -> Arc<Comparison> {
        let profiles = [before, after].map(|input| Arc::new(Profile::parse(input).unwrap()));
        Arc::new(Comparison::new(profiles, Default::default()))
    }

    #[test]
    fn doubling_every_count_preserves_sample_shares() {
        let comparison = compare("main 4\nmain;hot 6", "main 8\nmain;hot 12");
        assert!(comparison.changes.is_empty());
    }

    #[test]
    fn ranks_exact_stacks_by_normalized_self_samples_and_searches_callers() {
        let comparison = compare(
            "main 2\nmain;worker 5\nother;worker 3",
            "main 2\nmain;worker 6\nmain;new 12",
        );
        let rows: Vec<_> = comparison
            .changes
            .iter()
            .map(|change| {
                (
                    change.stack(&comparison),
                    change.counts,
                    comparison.delta(change),
                )
            })
            .collect();
        assert_eq!(
            rows,
            [
                ("main → new".into(), [0, 12], "+60.00 pp".into()),
                ("other → worker".into(), [3, 0], "-30.00 pp".into()),
                ("main → worker".into(), [5, 6], "-20.00 pp".into()),
                ("main".into(), [2, 2], "-10.00 pp".into()),
            ]
        );
        assert_eq!(comparison.filter("mAin").indices(), [0, 2, 3]);
        assert_eq!(comparison.filter("WORKER").indices(), [1, 2]);
        assert!(comparison.filter("main|worker").indices().is_empty());
    }

    #[test]
    fn distinguishes_raw_symbols_that_display_the_same_way() {
        let comparison = compare("root;foo\u{202e}bar 1", "root;foo\\u{202e}bar 1");
        assert_eq!(comparison.changes.len(), 2);
        assert_eq!(comparison.changes[0].counts, [0, 1]);
        assert_eq!(comparison.changes[1].counts, [1, 0]);
        assert_eq!(comparison.filter("foo\\u{202e}bar").indices(), [0, 1]);
    }

    #[test]
    fn retains_both_source_frames_when_one_side_only_has_descendant_samples() {
        let comparison = compare("main;worker 4", "main;worker;child 5");
        let worker = comparison
            .changes()
            .iter()
            .find(|change| change.counts() == [4, 0])
            .unwrap();
        let [before, after] = worker.frame_ids().map(Option::unwrap);
        let [before, after] = [
            comparison.profiles()[0].frame(before),
            comparison.profiles()[1].frame(after),
        ];
        assert_eq!((before.name.as_str(), before.own_samples), ("worker", 4));
        assert_eq!(
            (after.name.as_str(), after.own_samples, after.samples),
            ("worker", 0, 5)
        );
        let child = comparison
            .changes()
            .iter()
            .find(|change| change.counts() == [0, 5])
            .unwrap();
        assert_eq!(child.frame_ids()[0], None);
    }

    #[test]
    fn full_range_sample_counts_do_not_overflow() {
        let before = format!("left {}", u64::MAX);
        let after = format!("right {}", u64::MAX);
        let comparison = compare(&before, &after);
        assert_eq!(comparison.delta(&comparison.changes[0]), "+100.00 pp");
        assert_eq!(comparison.delta(&comparison.changes[1]), "-100.00 pp");
    }
}
