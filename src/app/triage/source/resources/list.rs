//! Paging and filtering shared by the peak and same-interval tables.
use std::sync::{Arc, OnceLock};

pub(super) const PAGE: usize = 8;

#[derive(Clone)]
pub enum ListAction {
    Expand(bool),
    Filter(String),
    Page { from: usize, to: usize },
    Inspect(usize),
}

#[derive(Clone, Default)]
pub(in crate::app::triage::source) struct ListState {
    pub(super) page: Option<usize>,
    pub(super) query: String,
    // Offsets in the original ranking, never in a shortened list.
    indices: OnceLock<Arc<[usize]>>,
}

impl ListState {
    pub(in crate::app::triage::source) fn expanded(&self) -> bool {
        self.page.is_some()
    }

    pub(in crate::app::triage::source) fn reset_rows(&mut self) {
        self.indices.take();
        self.page = self.page.map(|_| 0);
    }

    pub(in crate::app::triage::source) fn update(&mut self, action: ListAction) -> Option<usize> {
        match action {
            ListAction::Expand(show) => self.page = show.then_some(self.page.unwrap_or(0)),
            ListAction::Filter(query) if self.expanded() && query != self.query => {
                self.query = query;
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

    pub(super) fn indices<'a>(&self, cpu: bool, names: impl Iterator<Item = &'a str>) -> &[usize] {
        self.indices.get_or_init(|| {
            let query = self.query.trim().to_lowercase();
            let ranges = cpu.then(|| cpu_ranges(&query)).flatten();
            names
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
                .collect()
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
    fn triage_cpu_filter_preserves_original_indices_and_rejects_hidden_rows() {
        let mut list = ListState::default();
        let cpus = ["1", "10", "11", "2", "4", "0", "8", "9", "3", "5", "7", "6"];
        list.update(ListAction::Expand(true));
        assert_eq!(list.indices(true, cpus.into_iter()).len(), 12);
        list.update(ListAction::Page { from: 0, to: 1 });
        assert_eq!(list.update(ListAction::Inspect(0)), None);
        list.update(ListAction::Filter("1".into()));
        assert_eq!(list.page, Some(0));
        assert_eq!(list.update(ListAction::Inspect(11)), None);
        assert_eq!(list.indices(true, cpus.into_iter()), &[0]);
        assert_eq!(list.update(ListAction::Inspect(1)), None);
        list.update(ListAction::Filter("CPU 2, 5–8, 7".into()));
        assert_eq!(list.indices(true, cpus.into_iter()), &[3, 6, 9, 10, 11]);
        assert_eq!(list.update(ListAction::Inspect(11)), Some(11));
        for invalid in ["5-2", "3,,4", "0-4294967296", "cpu", "1,x"] {
            list.update(ListAction::Filter(invalid.into()));
            assert!(list.indices(true, cpus.into_iter()).is_empty());
        }
        list.update(ListAction::Filter("0-4294967295".into()));
        assert_eq!(list.indices(true, cpus.into_iter()).len(), 12);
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
            list.indices(false, ["sda", "nvme0n1", "nvme1n1"].into_iter()),
            &[1, 2]
        );
        list.reset_rows();
        assert!(list.indices(false, ["sdb"].into_iter()).is_empty());
        list.reset_rows();
        assert_eq!(list.indices(false, ["NVMe0n1"].into_iter()), &[0]);
        list.update(ListAction::Filter("".into()));
        assert_eq!(list.indices(false, ["sda", "nvme0n1"].into_iter()), &[0, 1]);
    }
}
