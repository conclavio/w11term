use super::*;
use w11term::ssh::health::{
    HISTORY_INTERVAL,
    process_memory::history::{
        History,
        summary::{Sample, Series},
    },
};

pub(super) const TITLE: &str = "Saved SSH process memory history";
const RECORDING: &str = "Process memory recording";
const SELECTOR: &str = "Process memory history sample";

#[derive(Clone)]
pub struct Review {
    pub(super) path: Option<PathBuf>,
    pub(super) history: Arc<History>,
    pub(super) baseline: super::recording_baseline::Picker,
    pub(super) peak_times: [Option<DateTime<FixedOffset>>; 3],
    pub(super) log_visit: Arc<()>,
    pub(super) selected: usize,
    pub(super) expanded: [bool; 3],
    pub(super) groups_expanded: bool,
}

impl Review {
    pub(super) fn open(path: PathBuf) -> anyhow::Result<Self> {
        let history = Arc::new(History::open(&path)?);
        Ok(Self::new(history, Some(path)))
    }

    pub(super) fn new(history: Arc<History>, path: Option<PathBuf>) -> Self {
        let summary = history.summary();
        let selected = summary.resident.peak_bucket().unwrap_or_else(|| {
            history
                .buckets()
                .iter()
                .position(Option::is_some)
                .expect("validated memory history")
        });
        let peak_times = summary.peak_sample_times();
        Self {
            path,
            history,
            baseline: super::recording_baseline::Picker::default(),
            peak_times,
            log_visit: Arc::new(()),
            selected,
            expanded: [false; 3],
            groups_expanded: false,
        }
    }

    pub(super) fn title(&self) -> &'static str {
        if self.path.is_none() {
            RECORDING
        } else {
            TITLE
        }
    }

    pub(super) fn select(&mut self, index: usize) {
        if index < self.history.buckets().len() {
            self.selected = index;
        }
    }

    pub(super) fn analysis(&self, index: usize) -> Option<String> {
        if index != self.selected || !self.baseline.idle() {
            return None;
        }
        self.history.analysis(index)
    }

    pub(super) fn view(
        &self,
        visit: &Arc<()>,
        export_idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let source = self
            .path
            .as_ref()
            .map_or("Current recording".into(), |path| path.to_string_lossy());
        let mut rows = identity_rows(&source, self.history.first_reading());
        if let Some(notice) = self.baseline.notice() {
            rows.insert(0, KeyedView::new("baseline-status", caption(notice)));
        }
        let summary = self.history.summary();
        rows.push(KeyedView::new(
            "coverage",
            caption(&self.history.coverage_label()),
        ));
        let values = |read: fn(&Sample) -> Option<u64>| -> Vec<Option<u64>> {
            summary
                .buckets
                .iter()
                .map(|sample| sample.as_ref().and_then(read))
                .collect()
        };
        let rss = values(|sample| sample.rss_bytes);
        let pss = values(|sample| sample.pss_bytes);
        let swap = values(|sample| sample.private_swap_bytes);
        let memory_scale = scale(rss.iter().chain(&pss));
        rows.extend([
            KeyedView::new("rss", metric("RSS", &summary.resident, &rss, memory_scale)),
            KeyedView::new(
                "pss",
                metric("PSS", &summary.proportional, &pss, memory_scale),
            ),
            KeyedView::new(
                "swap",
                metric(
                    "Private swap",
                    &summary.private_swap,
                    &swap,
                    scale(swap.iter()),
                ),
            ),
        ]);

        if !summary.cgroups.is_empty() {
            let content = if self.groups_expanded {
                StackPanel::new().spacing(6.0).keyed_children(
                    summary.cgroups.iter().enumerate().map(|(index, group)| {
                        KeyedView::new(
                            index,
                            StackPanel::new().children((
                                caption(group.path_label()),
                                caption(&format!("Memory · {}", group.memory.display())),
                                caption(&format!("Swap · {}", group.swap.display())),
                            )),
                        )
                    }),
                )
            } else {
                View::empty()
            };
            let expand_visit = visit.clone();
            rows.push(KeyedView::new(
                "group-usage",
                Expander::new()
                    .automation_name("Cgroup usage by path")
                    .horizontal_alignment(HorizontalAlignment::Stretch)
                    .is_expanded(self.groups_expanded)
                    .on_is_expanded_changed(ctx.callback(move |value| {
                        dispatch(Action::ExpandGroups(expand_visit.clone(), value))
                    }))
                    .slots([
                        SlotView::new(ExpanderSlot::Header, caption("Cgroup usage by path")),
                        SlotView::new(ExpanderSlot::Content, content),
                    ]),
            ));
        }

        let labels: Vec<_> = rss
            .iter()
            .zip(&summary.buckets)
            .enumerate()
            .map(|(index, (rss, sample))| {
                let value = match (rss, sample) {
                    (Some(rss), _) => format!("RSS {}", bytes(*rss)),
                    (_, Some(_)) => "RSS unavailable".into(),
                    _ => "No reading".into(),
                };
                format!("+{} s · {value}", index as u64 * HISTORY_INTERVAL.as_secs())
            })
            .collect();
        let selection_visit = visit.clone();
        rows.push(KeyedView::new(
            "sample-selector",
            ComboBox::new()
                .automation_name(SELECTOR)
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .items_source(labels)
                .selected_index(Some(self.selected))
                .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                    index.map_or(Message::ControlIdle, |index| {
                        dispatch(Action::SelectSample(selection_visit.clone(), index))
                    })
                })),
        ));
        if let Some(report) = &self.history.buckets()[self.selected] {
            let target = visit.clone();
            let selected = self.selected;
            let review = saved::comparison_button(
                "Review memory recording with OpenRouter…",
                "\u{e8f2}",
                export_idle && self.baseline.idle(),
                ctx.callback(move |_| dispatch(Action::ReviewRecording(target.clone(), selected))),
            );
            rows.push(sample_time_with_action(report.sampled_at, Some(review)));
            rows.extend(memory_rows(&report.memory, self.expanded, |section| {
                let visit = visit.clone();
                ctx.callback(move |value| dispatch(Action::Expand(visit.clone(), section, value)))
            }));
        } else {
            rows.push(KeyedView::new(
                "missing-sample",
                caption("No reading was recorded for this sample."),
            ));
        }
        StackPanel::new().spacing(7.0).keyed_children(rows)
    }
}

fn metric(label: &str, series: &Series, values: &[Option<u64>], scale: u64) -> View {
    StackPanel::new().spacing(2.0).children((
        TextBlock::new().text(label).font_size(14.0),
        resource_history::chart(label, values, scale, 12.0, bytes).unwrap_or_else(View::empty),
        caption(&series.display()),
    ))
}

fn scale<'a>(points: impl Iterator<Item = &'a Option<u64>>) -> u64 {
    points.flatten().copied().max().unwrap_or(1).max(1)
}
