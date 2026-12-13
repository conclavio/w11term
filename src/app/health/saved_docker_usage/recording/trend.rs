use super::*;

mod plot;

pub enum Edit {
    Open(String),
    Metric(usize),
    Select(usize),
    Inspect,
    Back,
}

pub(super) struct Trend {
    id: String,
    selected: usize,
    metric: Sort,
}

pub(super) struct Point<'a> {
    offset: u64,
    state: ReadingState<'a>,
}

enum ReadingState<'a> {
    Outside,
    Gap(GapReason),
    Absent { sampled_at: &'a str },
    Present { sampled_at: &'a str, row: &'a Row },
}

impl<'a> Point<'a> {
    pub(super) fn for_slot(slot: &'a RecordingSlot, id: &str) -> Self {
        let state = match &slot.sample {
            RecordingSample::Captured {
                sampled_at,
                containers,
            } => match containers.iter().find(|row| row.id == id) {
                Some(row) => ReadingState::Present { sampled_at, row },
                None => ReadingState::Absent { sampled_at },
            },
            RecordingSample::Gap { reason } => ReadingState::Gap(*reason),
        };
        Self {
            offset: slot.offset_seconds,
            state,
        }
    }

    pub(super) fn outside(offset: u64) -> Self {
        Self {
            offset,
            state: ReadingState::Outside,
        }
    }

    pub(super) fn offset(&self) -> u64 {
        self.offset
    }

    pub(super) fn row(&self) -> Option<&'a Row> {
        match self.state {
            ReadingState::Present { row, .. } => Some(row),
            _ => None,
        }
    }

    pub(super) fn sampled_at(&self) -> Option<&'a str> {
        match self.state {
            ReadingState::Present { sampled_at, .. } | ReadingState::Absent { sampled_at } => {
                Some(sampled_at)
            }
            ReadingState::Outside | ReadingState::Gap(_) => None,
        }
    }

    pub(super) fn value(&self, metric: Sort) -> Option<u64> {
        metric.saved_value(self.row()?.usage.as_ref()?)
    }

    pub(super) fn status(&self, metric: Sort) -> String {
        match self.state {
            ReadingState::Outside => "Outside this recording".into(),
            ReadingState::Gap(reason) => gap_label(reason).into(),
            ReadingState::Absent { .. } => "Container not present".into(),
            ReadingState::Present { row, .. } if row.usage.is_none() => "No usage reported".into(),
            ReadingState::Present { .. } => self.value(metric).map_or_else(
                || "Metric unavailable".into(),
                |value| format_value(metric, value),
            ),
        }
    }

    fn label(&self, metric: Sort) -> String {
        format!("+{} s · {}", self.offset, self.status(metric))
    }
}

pub(super) fn paired_charts(points: [&[Point<'_>]; 2], selected: usize, metric: Sort) -> [View; 2] {
    let ceiling = plot::ceiling(&points, metric);
    let [before, after] = points;
    [
        plot::view_with_scale(
            before,
            selected,
            metric,
            ceiling,
            "Before Docker usage trend chart",
        ),
        plot::view_with_scale(
            after,
            selected,
            metric,
            ceiling,
            "After Docker usage trend chart",
        ),
    ]
}

impl Trend {
    pub(super) fn view(
        &self,
        recording: &Recording,
        visit: &Arc<()>,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let points: Vec<_> = recording
            .slots()
            .iter()
            .map(|slot| Point::for_slot(slot, &self.id))
            .collect();
        let Some((point, latest)) = points
            .get(self.selected)
            .zip(points.iter().rev().find_map(Point::row))
        else {
            return View::empty();
        };
        let labels = points
            .iter()
            .map(|point| point.label(self.metric))
            .collect::<Vec<_>>();
        let metric = visit.clone();
        let select = visit.clone();
        let inspect = visit.clone();
        let sampled = point.sampled_at().map_or_else(View::empty, |time| {
            caption(&format!("Sampled · {}", local_time(time))).into()
        });
        let former_name = point
            .row()
            .filter(|row| row.name != latest.name)
            .map_or_else(View::empty, |row| {
                caption(&format!(
                    "Name at sample · {}",
                    diagnostics::safe_text(&row.name)
                ))
                .into()
            });
        StackPanel::new().spacing(8.0).children((
            detail(
                "Container usage trend",
                &diagnostics::safe_text(&latest.name),
            ),
            caption(&format!("ID {}", self.id)).is_text_selection_enabled(true),
            ComboBox::new()
                .automation_name("Docker trend metric")
                .items_source(Sort::OPTIONS.map(|(_, label)| label))
                .selected_index(
                    Sort::OPTIONS
                        .iter()
                        .position(|(sort, _)| *sort == self.metric),
                )
                .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                    index.map_or(Message::ControlIdle, |index| {
                        edit(&metric, Edit::Metric(index))
                    })
                })),
            plot::view(&points, self.selected, self.metric),
            ComboBox::new()
                .automation_name("Docker trend sample")
                .items_source(labels)
                .selected_index(Some(self.selected))
                .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                    index.map_or(Message::ControlIdle, |index| {
                        edit(&select, Edit::Select(index))
                    })
                })),
            sampled,
            former_name,
            caption(&point.status(self.metric)),
            Button::new()
                .style(ButtonStyle::Subtle)
                .horizontal_alignment(HorizontalAlignment::Left)
                .is_enabled(point.row().is_some())
                .on_click(ctx.callback(move |_| edit(&inspect, Edit::Inspect)))
                .content("Open selected sample"),
        ))
    }
}

impl Browser {
    pub(in crate::app::health::saved_docker_usage) fn has_filter(&self) -> bool {
        self.trend.is_none()
    }

    pub(in crate::app::health::saved_docker_usage) fn trend_back(
        &self,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<(&'static str, Callback<()>)> {
        self.trend.as_ref()?;
        let visit = self.visit.clone();
        Some((
            "Back to recording",
            ctx.callback(move |_| edit(&visit, Edit::Back)),
        ))
    }

    pub(super) fn trend_button(
        &self,
        id: &str,
        name: &str,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let id = id.to_owned();
        let visit = self.visit.clone();
        saved::comparison_button(
            &format!("Usage trend for {}", diagnostics::safe_text(name)),
            "\u{e9d9}",
            true,
            ctx.callback(move |_| edit(&visit, Edit::Open(id.clone()))),
        )
    }

    pub(super) fn edit_trend(&mut self, action: Edit) {
        let slots = self.recording.slots();
        match action {
            Edit::Open(id)
                if self.trend.is_none()
                    && slots
                        .iter()
                        .any(|slot| Point::for_slot(slot, &id).row().is_some()) =>
            {
                self.visit = Arc::new(());
                self.trend = Some(Trend {
                    id,
                    selected: self.selected,
                    metric: self.sort,
                });
            }
            Edit::Select(index) if index < slots.len() => {
                if let Some(trend) = &mut self.trend {
                    trend.selected = index;
                }
            }
            Edit::Metric(index) => {
                if let Some(trend) = &mut self.trend
                    && let Some(&(metric, _)) = Sort::OPTIONS.get(index)
                {
                    trend.metric = metric;
                }
            }
            Edit::Inspect => {
                let Some(trend) = &self.trend else { return };
                if Point::for_slot(&slots[trend.selected], &trend.id)
                    .row()
                    .is_some()
                {
                    let index = trend.selected;
                    let id = trend.id.clone();
                    self.trend = None;
                    self.visit = Arc::new(());
                    self.jump_to_sample(index, id);
                }
            }
            Edit::Back if self.trend.is_some() => {
                self.trend = None;
                self.visit = Arc::new(());
            }
            _ => {}
        }
    }

    pub(super) fn jump_to_sample(&mut self, index: usize, id: String) {
        self.selected = index;
        self.query = id;
        self.page = 0;
        self.show_peaks = false;
        self.budget.expanded = false;
    }
}

pub(super) fn format_value(metric: Sort, value: u64) -> String {
    match metric {
        Sort::Memory => bytes(value),
        Sort::Cpu | Sort::MemoryLimit => format_percent(value),
    }
}

fn edit(visit: &Arc<()>, action: Edit) -> Message {
    super::edit(visit, super::Edit::Trend(action))
}

#[cfg(test)]
mod tests {
    use super::*;
    use w11term::ssh::health::saved::docker_usage::Reading;

    #[test]
    fn distinguishes_missing_slots_and_tracks_renames_by_id_with_zero_values() {
        let id = "a".repeat(64);
        let replacement_id = "b".repeat(64);
        let name = "gateway";
        let reading = Reading {
            cpu_basis_points: None,
            memory_used_bytes: Some(0),
            memory_limit_basis_points: None,
            memory_display: String::new(),
            network_display: String::new(),
            block_io_display: String::new(),
            tasks: None,
        };
        let at = "2026-11-01T01:30:06.950-08:00";
        let capture = |offset_seconds, row| RecordingSlot {
            offset_seconds,
            sample: RecordingSample::Captured {
                sampled_at: at.into(),
                containers: vec![row],
            },
        };
        let first = capture(
            0,
            Row {
                id: id.clone(),
                name: name.into(),
                usage: Some(reading.clone()),
            },
        );
        let renamed = capture(
            5,
            Row {
                id: id.clone(),
                name: "gateway-v2".into(),
                usage: None,
            },
        );
        let replacement = capture(
            10,
            Row {
                id: replacement_id,
                name: name.into(),
                usage: Some(reading),
            },
        );
        let missed = RecordingSlot {
            offset_seconds: 15,
            sample: RecordingSample::Gap {
                reason: GapReason::MissedInterval,
            },
        };
        let zero = Point::for_slot(&first, &id);
        assert_eq!(zero.value(Sort::Memory), Some(0));
        assert_eq!(zero.status(Sort::Cpu), "Metric unavailable");
        let renamed = Point::for_slot(&renamed, &id);
        assert_eq!(renamed.row().unwrap().name, "gateway-v2");
        assert_eq!(renamed.status(Sort::Cpu), "No usage reported");
        assert_eq!(renamed.sampled_at(), Some(at));
        let absent = Point::for_slot(&replacement, &id);
        assert!(absent.row().is_none());
        assert_eq!(absent.label(Sort::Cpu), "+10 s · Container not present");
        assert_eq!(absent.sampled_at(), Some(at));
        let missed = Point::for_slot(&missed, &id);
        assert!(missed.row().is_none());
        assert_eq!(missed.label(Sort::Cpu), "+15 s · Missed interval");
        assert_eq!(missed.sampled_at(), None);
    }
}
