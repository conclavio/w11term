//! Paging and filtering shared by the peak and same-interval tables.
use std::sync::{Arc, OnceLock, Weak};
use w11term::triage_comparison::{FindingTimeline, ResourceReading, ResourceTable};

pub(super) const PAGE: usize = 8;

// The action bar is built just before the table. Its identity must be
// available before the first render fills in the ordered row indices.
pub type Ranking = Weak<OnceLock<Vec<usize>>>;

#[derive(Clone)]
pub enum ListAction {
    Expand(bool),
    Filter(String),
    LargestChanges(bool),
    Page { from: usize, to: usize },
    Copy(Ranking),
    Inspect(usize),
}

#[derive(Clone, Default)]
pub(in crate::app::triage::source) struct ListState {
    pub(super) page: Option<usize>,
    pub(super) query: Arc<str>,
    pub(super) largest_changes: bool,
    pub(in crate::app::triage::source) feedback: Option<String>,
    // Offsets in the original ranking, never in a shortened list.
    indices: Arc<OnceLock<Vec<usize>>>,
}

#[derive(PartialEq, Eq)]
pub(in crate::app::triage::source) struct ListPosition {
    page: Option<usize>,
    query: Arc<str>,
    largest_changes: bool,
}

impl ListPosition {
    pub(in crate::app::triage::source) fn restore(&self) -> ListState {
        ListState {
            page: self.page,
            query: self.query.clone(),
            largest_changes: self.largest_changes,
            ..ListState::default()
        }
    }
}

impl ListState {
    pub(in crate::app::triage::source) fn position(&self) -> ListPosition {
        ListPosition {
            page: self.page,
            query: self.query.clone(),
            largest_changes: self.largest_changes,
        }
    }

    pub(in crate::app::triage::source) fn clear_feedback(&mut self) {
        self.feedback = None;
    }

    pub(in crate::app::triage::source) fn expanded(&self) -> bool {
        self.page.is_some()
    }

    pub(in crate::app::triage::source) fn reset_rows(&mut self) {
        self.indices = Arc::default();
        self.feedback = None;
        self.page = self.page.map(|_| 0);
    }

    pub(in crate::app::triage::source) fn ranking(&self) -> Ranking {
        Arc::downgrade(&self.indices)
    }

    pub(in crate::app::triage::source) fn displayed(&self, target: &Ranking) -> Option<&[usize]> {
        let rows = self.indices.get()?;
        (self.expanded() && !rows.is_empty() && target.ptr_eq(&self.ranking())).then_some(rows)
    }

    pub(in crate::app::triage::source) fn copy(
        &mut self,
        target: &Ranking,
        timeline: &FindingTimeline,
        table: ResourceTable<'_>,
    ) {
        let Some(indices) = self.displayed(target) else {
            return;
        };

        self.feedback = Some(match timeline.resource_text(table, indices) {
            Some(text) if w11term::clipboard::write(&text).is_ok() => {
                let noun = if indices.len() == 1 { "row" } else { "rows" };
                format!("Copied {} {noun}", indices.len())
            }
            Some(_) => "Could not copy the ranking. Try again.".into(),
            None => "Table too large to copy. Narrow the filter.".into(),
        });
    }

    pub(in crate::app::triage::source) fn update(&mut self, action: ListAction) -> Option<usize> {
        match action {
            ListAction::Expand(show) => {
                if !show {
                    self.feedback = None;
                    self.indices = Arc::default();
                }
                self.page = show.then_some(self.page.unwrap_or(0));
            }
            ListAction::Filter(query) if self.expanded() && query != self.query.as_ref() => {
                self.query = query.into();
                self.reset_rows();
            }
            ListAction::LargestChanges(enabled)
                if self.expanded() && enabled != self.largest_changes =>
            {
                self.largest_changes = enabled;
                self.reset_rows();
            }
            ListAction::Page { from, to } if self.page == Some(from) => {
                if to < self.indices.get()?.len().div_ceil(PAGE) {
                    self.page = Some(to);
                }
            }
            ListAction::Inspect(index) => {
                let rows = self.indices.get()?.get(self.page? * PAGE..)?;
                return rows.iter().take(PAGE).any(|&i| i == index).then_some(index);
            }
            _ => {}
        }
        None
    }

    // A cited row can be on a different page. Locate it in the reviewed
    // filter and sort order before allowing the normal row action.
    pub(in crate::app::triage::source) fn reveal<'a>(
        &mut self,
        index: usize,
        cpu: bool,
        names: impl Iterator<Item = &'a str>,
        comparison: Option<&[ResourceReading]>,
    ) -> Option<()> {
        self.page?;
        let offset = self
            .indices(cpu, names, comparison)
            .iter()
            .position(|&i| i == index)?;
        self.page = Some(offset / PAGE);
        Some(())
    }

    pub(super) fn indices<'a>(
        &self,
        cpu: bool,
        names: impl Iterator<Item = &'a str>,
        comparison: Option<&[ResourceReading]>,
    ) -> &[usize] {
        self.indices.get_or_init(|| {
            let query = self.query.trim().to_lowercase();
            let ranges = cpu.then(|| cpu_ranges(&query)).flatten();
            let mut order: Vec<_> = names
                .enumerate()
                .filter_map(|(index, name)| {
                    let matched = if query.is_empty() {
                        true
                    } else if cpu {
                        let id = name.parse::<u32>().ok()?;
                        ranges.as_ref()?.iter().any(|r| r.contains(&id))
                    } else {
                        name.to_lowercase().contains(&query)
                    };
                    matched.then_some(index)
                })
                .collect();
            if self.largest_changes
                && let Some(rows) = comparison
            {
                // Sort only the displayed offsets. Queued clicks still identify the
                // same original row, and ties keep the current-value ranking.
                let magnitude = |index: usize| {
                    let row = &rows[index];
                    row.baseline.map_or(-1.0, |v| (row.value - v).abs())
                };
                order.sort_by(|&a, &b| magnitude(b).total_cmp(&magnitude(a)));
            }
            order
        })
    }
}

// Test membership without enumerating IDs, even for a very large range.
fn cpu_ranges(query: &str) -> Option<Vec<std::ops::RangeInclusive<u32>>> {
    let number = |s: &str| s.trim().parse::<u32>().ok();
    let mut ranges = Vec::new();
    for part in query.split(',') {
        if ranges.len() == 64 {
            return None;
        }
        let part = part.trim();
        let part = part.strip_prefix("cpu").unwrap_or(part);
        let (first, last) = part.split_once(['-', '–']).unwrap_or((part, part));
        let range = number(first)?..=number(last)?;
        if range.is_empty() {
            return None;
        }
        ranges.push(range);
    }
    Some(ranges)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn triage_restored_ranking_keeps_position_without_reviving_old_callbacks() {
        let mut original = ListState::default();
        original.update(ListAction::Expand(true));
        original.update(ListAction::Filter("0-10".into()));
        original.update(ListAction::LargestChanges(true));
        let names = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11"];
        original.indices(true, names.into_iter(), None);
        original.update(ListAction::Page { from: 0, to: 1 });
        original.feedback = Some("Copied".into());
        let old_action = original.ranking();
        let position = original.position();
        original.update(ListAction::Filter("1".into()));
        let mut restored = position.restore();
        assert_eq!(restored.page, Some(1));
        assert!(restored.largest_changes && restored.feedback.is_none());
        assert_eq!(restored.indices(true, names.into_iter(), None).len(), 11);
        assert!(restored.displayed(&old_action).is_none());
        assert_eq!(restored.update(ListAction::Inspect(10)), Some(10));
        assert_eq!(restored.update(ListAction::Inspect(1)), None);
    }

    #[test]
    fn triage_ranked_citation_uses_filtered_pages_and_rejects_unreviewed_indices() {
        let mut list = ListState::default();
        let cpus = ["11", "0", "10", "4", "8", "7", "6", "5", "9", "2", "3", "1"];
        list.update(ListAction::Expand(true));
        list.update(ListAction::Filter("1-9".into()));
        assert!(list.reveal(11, true, cpus.into_iter(), None).is_some());
        assert_eq!(list.page, Some(1));
        assert_eq!(list.update(ListAction::Inspect(11)), Some(11));
        assert!(list.reveal(2, true, cpus.into_iter(), None).is_none());
        assert_eq!(list.page, Some(1));
        assert!(list.reveal(10, true, cpus.into_iter(), None).is_some());
        assert_eq!(list.page, Some(0));
        assert_eq!(list.update(ListAction::Inspect(10)), Some(10));
    }

    #[test]
    fn triage_review_cannot_follow_an_old_filter_pin_or_reopened_ranking() {
        let mut list = ListState::default();
        list.update(ListAction::Expand(true));
        let original = list.ranking();
        let paint = |s: &ListState| {
            s.indices(true, ["1", "10"].into_iter(), None);
        };
        assert!(list.displayed(&original).is_none());
        paint(&list);
        assert_eq!(list.displayed(&original), Some([0, 1].as_slice()));
        list.update(ListAction::Filter("1".into()));
        paint(&list);
        assert!(list.displayed(&original).is_none());
        let filtered = list.ranking();
        list.update(ListAction::LargestChanges(true));
        paint(&list);
        assert!(list.displayed(&filtered).is_none());
        let sorted = list.ranking();
        list.reset_rows();
        paint(&list);
        assert!(list.displayed(&sorted).is_none());
        let pinned = list.ranking();
        list.update(ListAction::Expand(false));
        list.update(ListAction::Expand(true));
        paint(&list);
        assert!(list.displayed(&pinned).is_none());
        list.update(ListAction::Filter("99".into()));
        paint(&list);
        assert!(list.displayed(&list.ranking()).is_none());
    }

    #[test]
    fn triage_cpu_filter_preserves_original_indices_and_rejects_hidden_rows() {
        let mut list = ListState::default();
        let cpus = ["1", "10", "11", "2", "4", "0", "8", "9", "3", "5", "7", "6"];
        list.update(ListAction::Expand(true));
        assert_eq!(list.indices(true, cpus.into_iter(), None).len(), 12);
        list.update(ListAction::Page { from: 0, to: 1 });
        assert_eq!(list.update(ListAction::Inspect(0)), None);
        list.update(ListAction::Filter("1".into()));
        assert_eq!(list.page, Some(0));
        assert_eq!(list.update(ListAction::Inspect(11)), None);
        assert_eq!(list.indices(true, cpus.into_iter(), None), &[0]);
        assert_eq!(list.update(ListAction::Inspect(1)), None);
        list.update(ListAction::Filter("CPU 2, 5–8, 7".into()));
        assert_eq!(
            list.indices(true, cpus.into_iter(), None),
            &[3, 6, 9, 10, 11]
        );
        assert_eq!(list.update(ListAction::Inspect(11)), Some(11));
        for invalid in ["5-2", "3,,4", "0-4294967296", "cpu", "1,x"] {
            list.update(ListAction::Filter(invalid.into()));
            assert!(list.indices(true, cpus.into_iter(), None).is_empty());
        }
        list.update(ListAction::Filter("0-4294967295".into()));
        assert_eq!(list.indices(true, cpus.into_iter(), None).len(), 12);
        list.update(ListAction::Page { from: 0, to: 1 });
        list.update(ListAction::Filter("0-4294967295".into()));
        assert_eq!(list.page, Some(1));
    }

    #[test]
    fn triage_name_filter_survives_sparse_intervals_without_reusing_row_offsets() {
        let mut list = ListState::default();
        list.update(ListAction::Expand(true));
        list.update(ListAction::Filter(" NvMe ".into()));
        assert_eq!(
            list.indices(false, ["sda", "nvme0n1", "nvme1n1"].into_iter(), None),
            &[1, 2]
        );
        list.reset_rows();
        assert!(list.indices(false, ["sdb"].into_iter(), None).is_empty());
        list.reset_rows();
        assert_eq!(list.indices(false, ["NVMe0n1"].into_iter(), None), &[0]);
        list.update(ListAction::Filter("".into()));
        assert_eq!(
            list.indices(false, ["sda", "nvme0n1"].into_iter(), None),
            &[0, 1]
        );
    }

    #[test]
    fn triage_largest_changes_use_both_signs_and_keep_unmeasured_rows_last() {
        let mut list = ListState::default();
        let names = ["7", "6", "5", "4", "3", "2", "1"];
        let row = |value, baseline| ResourceReading {
            resource: 0,
            stdout_line: 0,
            value,
            baseline,
            baseline_line: None,
            change: None,
        };
        let rows = [
            row(99.0, None),
            row(98.0, Some(98.0)),
            row(85.0, Some(5.0)),
            row(80.0, Some(0.0)),
            row(30.0, Some(45.0)),
            row(5.0, Some(85.0)),
            row(0.0, Some(90.0)),
        ];
        let indices = |s: &ListState| s.indices(true, names.into_iter(), Some(&rows)).to_vec();
        list.update(ListAction::Expand(true));
        assert_eq!(indices(&list), [0, 1, 2, 3, 4, 5, 6]);
        list.update(ListAction::LargestChanges(true));
        assert_eq!(indices(&list), [6, 2, 3, 5, 4, 1, 0]);
        list.update(ListAction::Filter("1-3".into()));
        assert_eq!(indices(&list), [6, 5, 4]);
        assert_eq!(list.update(ListAction::Inspect(6)), Some(6));
        list.update(ListAction::LargestChanges(false));
        assert_eq!(indices(&list), [4, 5, 6]);
    }
}
