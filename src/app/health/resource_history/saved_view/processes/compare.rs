use super::*;
use std::cmp::Reverse;
use w11term::diagnostic_text::signed_delta;

type Pair<'a> = [Option<&'a Ranking>; 2];

struct Change<'a> {
    pid: u32,
    started: u64,
    rows: [Option<&'a RankedProcess>; 2],
}

impl Change<'_> {
    fn label(&self) -> String {
        let name = match self.rows {
            [Some(a), Some(b)] if a.name != b.name => format!("{} → {}", a.name, b.name),
            [Some(row), _] | [_, Some(row)] => row.name.clone(),
            [None, None] => unreachable!(),
        };
        format!("{name} · PID {}", self.pid)
    }

    fn delta(&self, cpu: bool) -> String {
        let [Some(a), Some(b)] = self.rows else {
            return "—".into();
        };
        signed_delta(a.amount, b.amount, |n| {
            if cpu {
                format!("{}.{} pp", n / 10, n % 10)
            } else {
                bytes(n)
            }
        })
    }

    fn cells(&self, pair: Pair<'_>, cpu: bool) -> [String; 3] {
        let value = |i: usize| match (self.rows[i], pair[i]) {
            (Some(row), _) => row.value(cpu),
            (None, Some(_)) => "Not listed".into(),
            (None, None) => "No sample".into(),
        };
        [value(0), value(1), self.delta(cpu)]
    }
}

fn changes(pair: Pair<'_>, changes_only: bool) -> Vec<Change<'_>> {
    let mut matched = BTreeMap::new();
    for (side, ranking) in pair.into_iter().enumerate() {
        if let Some(ranking) = ranking {
            for row in ranking.rows.iter() {
                matched
                    .entry((row.pid, row.started))
                    .or_insert([None, None])[side] = Some(row);
            }
        }
    }
    let mut rows: Vec<_> = matched
        .into_iter()
        .filter(|(_, rows)| {
            !changes_only
                || !matches!(rows,
            [Some(a), Some(b)] if a.amount == b.amount && a.name == b.name)
        })
        .map(|((pid, started), rows)| Change { pid, started, rows })
        .collect();
    // Keep stable PID/start order for ties, with one-sided entries last.
    rows.sort_by_key(|row| {
        Reverse(
            row.rows[0]
                .zip(row.rows[1])
                .map(|(a, b)| a.amount.abs_diff(b.amount)),
        )
    });
    rows
}

pub(super) fn append_review(
    lines: &mut Vec<String>,
    pair: Pair<'_>,
    cpu: bool,
    changes_only: bool,
    aliases: &Aliases,
) {
    let rows = changes(pair, changes_only);
    if rows.is_empty() {
        lines.push(
            if changes_only {
                "No ranked process changes"
            } else {
                "No ranked processes"
            }
            .into(),
        );
    }
    for row in rows {
        let id = aliases.id(row.pid, row.started);
        let [before, after, delta] = row.cells(pair, cpu);
        lines.push(format!(
            "{id} · Before {before} · After {after} · Change {delta}"
        ));
    }
}

pub(super) fn view(
    slots: [Option<&Peaks>; 2],
    changes_only: bool,
    aliases: &Aliases,
    controls: &Controls<'_>,
) -> View {
    StackPanel::new().spacing(7.0).children((
        caption("Pinned and selected peaks · Matched by PID and start time. Not listed means the ranking omitted the process."),
        table(samples(slots,true), true, changes_only,aliases,controls),
        table(samples(slots,false), false, changes_only,aliases,controls),
    ))
}

fn cells([before, after, delta]: [String; 3], header: bool) -> View {
    let cell = |i, text: String| {
        TextBlock::new()
            .grid_column(i)
            .font_size(12.0)
            .foreground(if header {
                Color::rgb(181, 201, 222)
            } else {
                Color::rgb(232, 232, 232)
            })
            .text_wrapping(TextWrapping::Wrap)
            .text(text)
            .horizontal_alignment(HorizontalAlignment::Right)
    };
    Grid::new()
        .columns([GridLength::STAR; 3])
        .column_spacing(4.0)
        .children((cell(0, before), cell(1, after), cell(2, delta)))
}

fn table(
    pair: Pair<'_>,
    cpu: bool,
    changes_only: bool,
    aliases: &Aliases,
    controls: &Controls<'_>,
) -> View {
    let label = if cpu {
        "CPU by process"
    } else {
        "Resident memory by process"
    };
    if pair.iter().all(Option::is_none) {
        return caption(&format!("{label} · No rankings at either peak")).into();
    }
    let summary = |side: &str, ranking: Option<&Ranking>| {
        caption(&ranking.map_or_else(
            || format!("{side} · No sample"),
            |ranking| format!("{side} · {}% · {}", ranking.percent, stamp(ranking)),
        ))
    };
    let rows = changes(pair, changes_only);
    let empty = if changes_only && pair.into_iter().flatten().any(|r| !r.rows.is_empty()) {
        "No ranked process changes"
    } else {
        "No ranked processes"
    };
    StackPanel::new().spacing(4.0).keyed_children(
        [
            KeyedView::new("label", TextBlock::new().text(label)),
            KeyedView::new("before", summary("Pinned", pair[0])),
            KeyedView::new("after", summary("Selected", pair[1])),
            KeyedView::new(
                "header",
                if rows.is_empty() {
                    caption(empty).into()
                } else {
                    cells(["Pinned".into(), "Selected".into(), "Change".into()], true)
                },
            ),
        ]
        .into_iter()
        .chain(rows.iter().map(|row| {
            let label = aliases.local(row.pid, row.started, &row.label());
            KeyedView::new(
                format!("process-{}-{}", row.pid, row.started),
                controls.row(
                    cpu,
                    row.rows[1].or(row.rows[0]).unwrap(),
                    Border::new()
                        .padding(Thickness::xy(4.0, 3.0))
                        .background(Color::rgb(35, 37, 41))
                        .content(
                            StackPanel::new().spacing(2.0).children((
                                TextBlock::new()
                                    .text(label)
                                    .font_size(13.0)
                                    .text_wrapping(TextWrapping::Wrap),
                                cells(row.cells(pair, cpu), false),
                            )),
                        ),
                ),
            )
        })),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ranking(entries: &[(u32, u64, &str, u64)]) -> Ranking {
        Ranking {
            at: chrono::Local::now().fixed_offset(),
            percent: 89,
            partial: false,
            rows: entries
                .iter()
                .map(|&(pid, started, name, amount)| RankedProcess {
                    pid,
                    started,
                    name: name.to_owned(),
                    amount,
                })
                .collect(),
        }
    }

    #[test]
    fn rank_churn_and_pid_reuse_never_invent_a_change_from_zero() {
        let a = ranking(&[(4, 7, "same", 10), (5, 2, "left", 1000)]);
        let b = ranking(&[(4, 9, "same", 20), (8, 1, "right", 9000)]);
        let pair = [Some(&a), Some(&b)];
        let rows = changes(pair, true);
        assert_eq!(rows.len(), 4);
        assert!(rows.iter().all(|row| row.delta(true) == "—"));
        assert_eq!(rows[0].cells(pair, true), ["1.0%", "Not listed", "—"]);
        assert_eq!(rows[1].cells(pair, true), ["Not listed", "2.0%", "—"]);
        assert_eq!(rows[0].cells([Some(&a), None], true)[1], "No sample");
    }

    #[test]
    fn matched_rows_show_signed_magnitudes_and_respect_the_filter() {
        let a = ranking(&[(1, 1, "a", 10), (2, 2, "b", 100), (3, 3, "fixed", 22)]);
        let b = ranking(&[(3, 3, "fixed", 22), (2, 2, "c", 30), (1, 1, "a", 20)]);
        let pair = [Some(&a), Some(&b)];
        assert_eq!(changes(pair, false).len(), 3);
        let rows = changes(pair, true);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].label(), "b → c · PID 2");
        assert_eq!(rows[0].delta(true), "−7.0 pp");
        assert_eq!(rows[1].delta(true), "+1.0 pp");
        assert_eq!(rows[1].delta(false), format!("+{}", bytes(10)));
    }
}
