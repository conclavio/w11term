use super::super::trend::{Point, paired_charts};
use super::*;
use crate::app::health::log_comparison::Origin;
use w11term::ssh::health::{ContainerId, LogRange, log_snapshot::comparison::CaptureSource};

const SIDE_NAMES: [&str; 2] = ["Before", "After"];

#[derive(Clone, Copy)]
enum Evidence {
    Logs,
    Events,
}

impl Evidence {
    fn button(
        self,
        visit: &Arc<()>,
        source: Option<Connection>,
        offset: u64,
        enabled: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let (label, automation_name) = match self {
            Self::Logs => ("Compare logs", "Compare logs around samples"),
            Self::Events => ("Compare events", "Compare events around samples"),
        };
        let visit = visit.clone();
        Button::new()
            .style(ButtonStyle::Subtle)
            .automation_name(automation_name)
            .is_enabled(enabled)
            .on_click(ctx.callback(move |_| {
                source.map_or(Message::ControlIdle, |source| {
                    message(Action::CompareEvidence(
                        visit.clone(),
                        EvidenceRequest {
                            source,
                            offset,
                            evidence: self,
                        },
                    ))
                })
            }))
            .content(label)
    }

    fn capture_source(self, id: ContainerId, range: LogRange) -> CaptureSource {
        match self {
            Self::Logs => CaptureSource::DockerSample { id, range },
            Self::Events => CaptureSource::DockerSampleEvents { id, range },
        }
    }

    fn origin(self) -> Origin {
        match self {
            Self::Logs => Origin::DockerSamples,
            Self::Events => Origin::DockerEventSamples,
        }
    }
}

pub struct EvidenceRequest {
    source: Connection,
    offset: u64,
    evidence: Evidence,
}

pub enum Edit {
    Open([String; 2]),
    Metric(usize),
    Select(usize),
    Back,
}

pub(super) struct Trend {
    ids: [String; 2],
    name: String,
    offsets: Vec<u64>,
    selected: usize,
    metric: Sort,
}

impl Trend {
    pub(super) fn selection(&self, side: usize) -> Option<(u64, &str)> {
        Some((
            *self.offsets.get(self.selected)?,
            self.ids.get(side)?.as_str(),
        ))
    }

    pub(super) fn view(
        &self,
        recordings: &[Arc<Recording>; 2],
        app: &TerminalApp,
        visit: &Arc<()>,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let series = [0, 1]
            .map(|side| aligned_points(recordings[side].slots(), &self.offsets, &self.ids[side]));
        let [before, after] = series.each_ref().map(|points| &points[self.selected]);
        let [before_chart, after_chart] = paired_charts(
            series.each_ref().map(Vec::as_slice),
            self.selected,
            self.metric,
        );
        let metric = visit.clone();
        let select = visit.clone();
        let offset = self.offsets[self.selected];
        let source = matching_connection(&recordings[0], app);
        let comparable = [before, after]
            .into_iter()
            .all(|point| sample_range(point).is_some());
        let enabled = comparable && source.is_some() && app.export.pending.is_none();
        let evidence_note = if comparable && source.is_none() {
            caption("Use a matching SSH pane to compare logs or events").into()
        } else {
            View::empty()
        };
        let matching = if self.ids[0] == self.ids[1] {
            View::empty()
        } else {
            caption("Replacement matched by name").into()
        };
        StackPanel::new().spacing(8.0).children((
            detail("Docker usage trends", &self.name),
            matching,
            ComboBox::new()
                .automation_name("Docker paired trend metric")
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
            StackPanel::new().spacing(4.0).children((
                caption("Before"),
                before_chart,
                caption("After"),
                after_chart,
            )),
            caption("Time since recording start"),
            ComboBox::new()
                .automation_name("Docker paired trend offset")
                .items_source(
                    self.offsets
                        .iter()
                        .map(|offset| format!("+{offset} s"))
                        .collect::<Vec<_>>(),
                )
                .selected_index(Some(self.selected))
                .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                    index.map_or(Message::ControlIdle, |index| {
                        edit(&select, Edit::Select(index))
                    })
                })),
            caption(&change_label(
                self.metric,
                before.value(self.metric),
                after.value(self.metric),
            )),
            self.sample(0, before, visit, ctx),
            self.sample(1, after, visit, ctx),
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .horizontal_alignment(HorizontalAlignment::Left)
                .spacing(4.0)
                .children((
                    Evidence::Logs.button(visit, source, offset, enabled, ctx),
                    Evidence::Events.button(visit, source, offset, enabled, ctx),
                )),
            evidence_note,
        ))
    }

    fn capture_sources(
        &self,
        recordings: &[Arc<Recording>; 2],
        offset: u64,
        evidence: Evidence,
    ) -> Option<[CaptureSource; 2]> {
        if self.offsets.get(self.selected) != Some(&offset) {
            return None;
        }
        let [before, after] = [0, 1].map(|side| {
            let point = point_at(recordings[side].slots(), offset, &self.ids[side]);
            let (id, range) = sample_range(&point)?;
            Some(evidence.capture_source(id, range))
        });
        Some([before?, after?])
    }

    fn sample(
        &self,
        side: usize,
        point: &Point<'_>,
        visit: &Arc<()>,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let name = SIDE_NAMES[side];
        let sampled_at = point.sampled_at().map_or_else(View::empty, |stamp| {
            caption(&format!("{name} sampled · {}", local_time(stamp))).into()
        });
        let id = self.ids[side].clone();
        let offset = point.offset();
        let visit = visit.clone();
        let details = StackPanel::new().spacing(2.0).children((
            caption(&format!("{name} · {}", point.status(self.metric))),
            sampled_at,
        ));
        usage_row_actions(
            details,
            Button::new()
                .style(ButtonStyle::Subtle)
                .is_enabled(point.row().is_some())
                .on_click(ctx.callback(move |_| {
                    message(Action::Jump(visit.clone(), side, offset, id.clone()))
                }))
                .content(format!("Open {name} sample")),
        )
    }
}

impl Browser {
    pub(in crate::app::health::saved_docker_usage::recording) fn has_filter(&self) -> bool {
        self.trend.is_none()
    }

    pub(in crate::app::health::saved_docker_usage::recording) fn return_label(
        &self,
    ) -> &'static str {
        if self.trend.is_some() {
            "Back to trend comparison"
        } else {
            "Back to recording comparison"
        }
    }

    pub(in crate::app::health::saved_docker_usage::recording) fn trend_back(
        &self,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<(&'static str, Callback<()>)> {
        self.trend.as_ref()?;
        let visit = self.visit.clone();
        Some((
            "Back to recording comparison",
            ctx.callback(move |_| edit(&visit, Edit::Back)),
        ))
    }

    pub(super) fn trend_button(
        &self,
        ids: [&str; 2],
        name: &str,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let ids = ids.map(str::to_owned);
        let visit = self.visit.clone();
        saved::comparison_button(
            &format!("Compare trends for {name}"),
            "\u{e9d9}",
            true,
            ctx.callback(move |_| edit(&visit, Edit::Open(ids.clone()))),
        )
    }

    pub(super) fn edit_trend(&mut self, action: Edit) {
        match action {
            Edit::Open(ids) if self.trend.is_none() => {
                let Ok(report) = self.loaded.report(self.options()) else {
                    return;
                };
                let Some((before, after)) = report.containers.iter().find_map(|row| {
                    let (before, after) = row.before.as_ref().zip(row.after.as_ref())?;
                    (before.id == ids[0] && after.id == ids[1]).then_some((before, after))
                }) else {
                    return;
                };
                let name = pair_name([Some(before.name), Some(after.name)]);
                let offsets = aligned_offsets(
                    self.loaded
                        .recordings
                        .each_ref()
                        .map(|recording| recording.slots()),
                );
                self.visit = Arc::new(());
                self.trend = Some(Trend {
                    ids,
                    name,
                    offsets,
                    selected: 0,
                    metric: Sort::OPTIONS[self.metric].0,
                });
            }
            Edit::Metric(index) => {
                if let Some(trend) = &mut self.trend
                    && let Some(&(metric, _)) = Sort::OPTIONS.get(index)
                {
                    trend.metric = metric;
                }
            }
            Edit::Select(index) => {
                if let Some(trend) = &mut self.trend
                    && index < trend.offsets.len()
                {
                    trend.selected = index;
                }
            }
            Edit::Back if self.trend.is_some() => {
                self.trend = None;
                self.visit = Arc::new(());
            }
            _ => {}
        }
    }
}

impl TerminalApp {
    pub(super) fn compare_docker_recording_evidence(
        &mut self,
        visit: &Arc<()>,
        request: EvidenceRequest,
        ctx: &ComponentContext<Self>,
    ) {
        if !self.health.open || self.export.pending.is_some() {
            return;
        }
        let Some(saved::ViewState::DockerUsage(super::super::super::State::Recording(
            super::super::State::Comparison(State::Ready(browser)),
        ))) = &self.health.saved
        else {
            return;
        };
        let recordings = &browser.loaded.recordings;
        if !Arc::ptr_eq(visit, &browser.visit)
            || matching_connection(&recordings[0], self) != Some(request.source)
        {
            return;
        }
        let Some(sources) = browser
            .trend
            .as_ref()
            .and_then(|trend| trend.capture_sources(recordings, request.offset, request.evidence))
        else {
            return;
        };
        let source = request.source;
        let targets = self
            .history_log_session(source.pane, source.generation)
            .context("The matching SSH pane changed")
            .and_then(|session| {
                Ok([
                    session.health_target(source.generation)?,
                    session.health_target(source.generation)?,
                ])
            });
        self.compare_logs_from_saved_view(request.evidence.origin(), targets, sources, None, ctx);
    }
}

fn matching_connection(recording: &Recording, app: &TerminalApp) -> Option<Connection> {
    let endpoint = recording.endpoint();
    app.saved_log_connection((&endpoint.host, &endpoint.user, endpoint.port))
}

fn sample_range(point: &Point<'_>) -> Option<(ContainerId, LogRange)> {
    let id = ContainerId::parse(point.row()?.id.clone()).ok()?;
    let time = DateTime::parse_from_rfc3339(point.sampled_at()?).ok()?;
    Some((id, saved_logs::range_around(time)?))
}

fn aligned_offsets(slots: [&[RecordingSlot]; 2]) -> Vec<u64> {
    let mut offsets: Vec<_> = slots
        .into_iter()
        .flatten()
        .map(|slot| slot.offset_seconds)
        .collect();
    offsets.sort_unstable();
    offsets.dedup();
    offsets
}

fn aligned_points<'a>(slots: &'a [RecordingSlot], offsets: &[u64], id: &str) -> Vec<Point<'a>> {
    offsets
        .iter()
        .map(|&offset| point_at(slots, offset, id))
        .collect()
}

fn point_at<'a>(slots: &'a [RecordingSlot], offset: u64, id: &str) -> Point<'a> {
    match slots.binary_search_by_key(&offset, |slot| slot.offset_seconds) {
        Ok(index) => Point::for_slot(&slots[index], id),
        Err(_) => Point::outside(offset),
    }
}

fn change_label(metric: Sort, before: Option<u64>, after: Option<u64>) -> String {
    let Some((before, after)) = before.zip(after) else {
        return "Change unavailable".into();
    };
    let sign = match after.cmp(&before) {
        std::cmp::Ordering::Less => "−",
        std::cmp::Ordering::Equal => "",
        std::cmp::Ordering::Greater => "+",
    };
    let difference = before.abs_diff(after);
    let size = match metric {
        Sort::Memory => format!("{difference} B"),
        Sort::Cpu | Sort::MemoryLimit => format_points(difference),
    };
    format!("Change {sign}{size}")
}

fn edit(visit: &Arc<()>, action: Edit) -> Message {
    message(Action::Trend(visit.clone(), action))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aligns_the_union_without_equating_a_capture_gap_with_an_unscheduled_slot() {
        let failed = |offset_seconds| RecordingSlot {
            offset_seconds,
            sample: RecordingSample::Gap {
                reason: GapReason::CaptureFailed,
            },
        };
        let before = [failed(0), failed(5), failed(10)];
        let after = [failed(0), failed(5)];
        let offsets = aligned_offsets([&before, &after]);
        assert_eq!(offsets, [0, 5, 10]);
        let points = aligned_points(&after, &offsets, "container");
        assert_eq!(points[1].status(Sort::Cpu), "Capture failed");
        assert_eq!(points[2].status(Sort::Cpu), "Outside this recording");
        assert_eq!(points[2].offset(), 10);
        assert!(points[2].row().is_none());
    }

    #[test]
    fn compares_only_measured_values_and_keeps_signed_differences_exact() {
        assert_eq!(
            change_label(Sort::Cpu, Some(21_875), Some(15_000)),
            "Change −68.75 pp"
        );
        assert_eq!(change_label(Sort::Cpu, Some(0), Some(0)), "Change 0.00 pp");
        assert_eq!(
            change_label(Sort::Memory, Some(0), Some(u64::MAX)),
            format!("Change +{} B", u64::MAX)
        );
        assert_eq!(
            change_label(Sort::Cpu, None, Some(25_000)),
            "Change unavailable"
        );
    }
}
