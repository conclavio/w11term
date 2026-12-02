use super::*;
use w11term::ssh::health::process_memory::history::comparison::{
    Comparison, Metric, SeriesComparison,
};

pub(super) const TITLE: &str = "SSH process memory history comparison";

pub enum Action {
    Swap,
    ExpandGroups(bool),
}

pub struct Pair {
    pub(super) paths: [PathBuf; 2],
    comparison: Comparison,
    groups_expanded: bool,
}

impl Pair {
    pub(super) fn open(paths: [PathBuf; 2]) -> anyhow::Result<Self> {
        let comparison = Comparison::open(paths.each_ref().map(PathBuf::as_path))?;
        Ok(Self {
            paths,
            comparison,
            groups_expanded: false,
        })
    }

    pub(super) fn update(&mut self, action: Action) -> bool {
        match action {
            Action::Swap => {
                self.paths.swap(0, 1);
                self.comparison.swap();
                true
            }
            Action::ExpandGroups(expanded) => {
                self.groups_expanded = expanded;
                false
            }
        }
    }

    pub(super) fn swap_button(&self, visit: &Arc<()>, ctx: &ViewContext<TerminalApp>) -> View {
        let visit = visit.clone();
        saved::comparison_button(
            "Swap Before and After memory histories",
            "\u{e8ab}",
            true,
            ctx.callback(move |_| {
                dispatch(super::Action::CompareHistories(visit.clone(), Action::Swap))
            }),
        )
    }

    pub(super) fn view(&self, visit: &Arc<()>, ctx: &ViewContext<TerminalApp>) -> View {
        let mut rows: Vec<_> = ["Before", "After"]
            .into_iter()
            .zip(self.paths.iter().zip(self.comparison.histories()))
            .map(|(label, (path, history))| {
                let first = history.first_reading();
                let time = first
                    .sampled_at
                    .with_timezone(&Local)
                    .format("%Y-%m-%d %H:%M:%S %:z");
                let mut rows = identity_rows(&path.to_string_lossy(), first);
                rows.insert(
                    0,
                    KeyedView::new("side", TextBlock::new().text(label).font_size(14.0)),
                );
                rows.push(KeyedView::new(
                    "first-reading",
                    caption(&format!("First reading · {time}")),
                ));
                rows.push(KeyedView::new(
                    "coverage",
                    caption(&history.coverage_label()),
                ));
                KeyedView::new(label, StackPanel::new().spacing(3.0).keyed_children(rows))
            })
            .collect();
        if !self.comparison.same_recorded_identity {
            rows.push(KeyedView::new(
                "identity-change",
                caption("Different recorded SSH endpoints or process identities"),
            ));
        }
        rows.push(KeyedView::new(
            "alignment",
            caption("Charts align by elapsed time from each recording’s start."),
        ));
        rows.extend(
            self.comparison
                .metrics
                .iter()
                .map(|metric| KeyedView::new(metric.id, metric_view(metric))),
        );
        if !self.comparison.cgroups.is_empty() {
            rows.push(KeyedView::new("groups", self.groups(visit, ctx)));
        }
        StackPanel::new().spacing(9.0).keyed_children(rows)
    }

    fn groups(&self, visit: &Arc<()>, ctx: &ViewContext<TerminalApp>) -> View {
        let content = if self.groups_expanded {
            StackPanel::new().spacing(7.0).keyed_children(
                self.comparison
                    .cgroups
                    .iter()
                    .enumerate()
                    .map(|(index, group)| {
                        let mut title = group.path_label().to_owned();
                        if let Some(side) = group.side_label() {
                            title.push_str(&format!(" · {side}"));
                        }
                        KeyedView::new(
                            index,
                            StackPanel::new().spacing(3.0).children((
                                caption(&title),
                                caption("Group memory"),
                                readings(&group.memory),
                                caption("Group swap"),
                                readings(&group.swap),
                            )),
                        )
                    }),
            )
        } else {
            View::empty()
        };
        let visit = visit.clone();
        let title = "Compare cgroup usage by path";
        Expander::new()
            .automation_name(title)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .is_expanded(self.groups_expanded)
            .on_is_expanded_changed(ctx.callback(move |open| {
                dispatch(super::Action::CompareHistories(
                    visit.clone(),
                    Action::ExpandGroups(open),
                ))
            }))
            .slots([
                SlotView::new(ExpanderSlot::Header, caption(title)),
                SlotView::new(ExpanderSlot::Content, content),
            ])
    }
}

fn metric_view(metric: &Metric) -> View {
    let scale = metric
        .timeline_bytes
        .iter()
        .flatten()
        .flatten()
        .copied()
        .max()
        .unwrap_or(1)
        .max(1);
    let mut plots = Vec::with_capacity(4);
    for (row, (side, samples)) in ["Before", "After"]
        .into_iter()
        .zip(&metric.timeline_bytes)
        .enumerate()
    {
        let name = format!("{side} {}", metric.label);
        if let Some(plot) = resource_history::chart(&name, samples, scale, 12.0, bytes) {
            plots.push(KeyedView::new(side, caption(side).grid_row(row as i32)));
            plots.push(KeyedView::new(
                name,
                Border::new()
                    .grid_row(row as i32)
                    .grid_column(1)
                    .content(plot),
            ));
        }
    }
    StackPanel::new().spacing(2.0).children((
        TextBlock::new().text(metric.label).font_size(15.0),
        Grid::new()
            .rows([GridLength::Auto; 2])
            .columns([GridLength::Auto, GridLength::STAR])
            .column_spacing(6.0)
            .keyed_children(plots),
        readings(&metric.series),
    ))
}

fn readings(series: &SeriesComparison) -> View {
    StackPanel::new().keyed_children(
        std::iter::once(KeyedView::new("coverage", caption(&series.coverage()))).chain(
            series
                .readings()
                .map(|(name, change)| KeyedView::new(name, detail(name, &change.display()))),
        ),
    )
}
