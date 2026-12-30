//! Compare counts by exact cell spelling. The displayed order and filter
//! never decide which values belong to either snapshot.
use super::*;
use std::cmp::Reverse;
use std::collections::HashMap;

pub struct CountSnapshot {
    pub(super) label: String,
    pub(super) rows: Arc<[ValueCount]>,
    pub(super) total: usize,
}

pub struct Comparison {
    before: Arc<CountSnapshot>,
    // Keep indices into immutable snapshots. Large matches are never copied
    // and a value missing from either side has a count of zero there.
    changes: Vec<(Option<usize>, Option<usize>)>,
}

#[derive(Clone)]
pub(super) struct Table {
    pub(super) current: Arc<CountSnapshot>,
    pub(super) comparison: Option<Arc<Comparison>>,
}

pub(super) struct Row<'a> {
    pub(super) value: &'a str,
    pub(super) count: usize,
    pub(super) before: Option<usize>,
}

impl Comparison {
    pub(super) fn build(
        before: Arc<CountSnapshot>,
        current: &CountSnapshot,
        cancelled: impl Fn() -> bool,
    ) -> Option<Self> {
        let mut prior = HashMap::with_capacity(before.rows.len());
        for (i, row) in before.rows.iter().enumerate() {
            if cancelled() {
                return None;
            }
            prior.insert(row.value.as_ref(), i);
        }
        let mut changes = Vec::new();
        for (i, row) in current.rows.iter().enumerate() {
            if cancelled() {
                return None;
            }
            let old = prior.remove(row.value.as_ref());
            if old.is_none_or(|j| before.rows[j].count != row.count) {
                changes.push((old, Some(i)));
            }
        }
        // Stable ties follow the ranked current list, then the pinned one.
        for (i, row) in before.rows.iter().enumerate() {
            if cancelled() {
                return None;
            }
            if prior.contains_key(row.value.as_ref()) {
                changes.push((Some(i), None))
            }
        }
        changes.sort_by_key(|&(old, new)| {
            let a = old.map_or(0, |i| before.rows[i].count);
            let b = new.map_or(0, |i| current.rows[i].count);
            Reverse(a.abs_diff(b))
        });
        Some(Self { before, changes })
    }
}

impl Table {
    pub(super) fn len(&self) -> usize {
        self.comparison
            .as_ref()
            .map_or(self.current.rows.len(), |diff| diff.changes.len())
    }

    pub(super) fn row(&self, i: usize) -> Row<'_> {
        if let Some(diff) = &self.comparison {
            let (old, new) = diff.changes[i];
            let before = old.map(|j| &diff.before.rows[j]);
            let now = new.map(|j| &self.current.rows[j]);
            Row {
                value: &now.or(before).unwrap().value,
                before: Some(before.map_or(0, |r| r.count)),
                count: now.map_or(0, |r| r.count),
            }
        } else {
            let row = &self.current.rows[i];
            Row {
                value: &row.value,
                before: None,
                count: row.count,
            }
        }
    }

    pub(super) fn columns(&self, row: Option<&Row<'_>>) -> View {
        let preview = row.map_or_else(|| "Value".to_owned(), |r| super::preview(r.value));
        let base = Grid::new().column_spacing(10.0);
        let base = if row.is_none() {
            base.margin(Thickness::new(12.0, 0.0, 12.0, 0.0))
        } else {
            base
        };
        let number = |col, text: String| {
            TextBlock::new()
                .grid_column(col)
                .horizontal_alignment(HorizontalAlignment::Right)
                .text(text)
                .text_trimming(TextTrimming::CharacterEllipsis)
        };
        let value = TextBlock::new()
            .text(preview)
            .text_trimming(TextTrimming::CharacterEllipsis);
        if self.comparison.is_some() {
            let (old, now, change) = row.map_or_else(
                || ("Before".into(), "Now".into(), "Change".into()),
                |r| {
                    let before = r.before.unwrap();
                    (
                        before.to_string(),
                        r.count.to_string(),
                        format!("{:+}", r.count as i64 - before as i64),
                    )
                },
            );
            base.columns([
                GridLength::STAR,
                GridLength::Pixel(68.0),
                GridLength::Pixel(68.0),
                GridLength::Pixel(76.0),
            ])
            .children((value, number(1, old), number(2, now), number(3, change)))
        } else {
            let (count, share) = row.map_or_else(
                || ("Count".into(), "Share".into()),
                |r| {
                    let percent = 100.0 * r.count as f64 / self.current.total as f64;
                    (
                        r.count.to_string(),
                        if percent < 0.1 {
                            "<0.1%".into()
                        } else {
                            format!("{percent:.1}%")
                        },
                    )
                },
            );
            base.columns([
                GridLength::Pixel(76.0),
                GridLength::STAR,
                GridLength::Pixel(64.0),
            ])
            .children((number(0, count), value.grid_column(1), number(2, share)))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(values: &[(&str, usize)]) -> Arc<CountSnapshot> {
        Arc::new(CountSnapshot {
            label: "test".into(),
            rows: values
                .iter()
                .map(|&(value, count)| ValueCount {
                    value: value.into(),
                    count,
                })
                .collect(),
            total: values.iter().map(|(_, n)| n).sum(),
        })
    }

    #[test]
    fn find_counts_join_includes_new_and_disappeared_values_and_orders_changes() {
        let before = snapshot(&[("A", 8), ("old", 7), ("b", 5), ("x", 4), ("same", 2)]);
        let current = snapshot(&[("b", 8), ("new", 7), ("A", 5), ("same", 2), ("X", 1)]);
        assert!(Comparison::build(before.clone(), &current, || true).is_none());
        let diff = Comparison::build(before, &current, || false).unwrap();
        let table = Table {
            current,
            comparison: Some(Arc::new(diff)),
        };
        let values: Vec<_> = (0..table.len())
            .map(|i| {
                let row = table.row(i);
                (row.value, row.before.unwrap(), row.count)
            })
            .collect();
        assert_eq!(
            values,
            [
                ("new", 0, 7),
                ("old", 7, 0),
                ("x", 4, 0),
                ("b", 5, 8),
                ("A", 8, 5),
                ("X", 0, 1)
            ]
        );
        assert_eq!(filter_values(&table, "x", || false), [2, 5]);
    }

    #[test]
    fn find_counts_comparing_identical_lists_has_no_differences() {
        let a = snapshot(&[("stable", 4)]);
        assert!(
            Comparison::build(a.clone(), &a, || false)
                .unwrap()
                .changes
                .is_empty()
        );
    }
}
