//! Single-file selection is in chart bins. Convert to absolute file time only
//! at the viewer and export boundary, and never fall back to the whole file.
use super::*;

pub(super) mod review;

pub enum Change {
    Expanded(bool),
    Metric(plot::Metric),
    Review(RangeInclusive<usize>),
    Pick(RangeInclusive<usize>),
    End { first: usize, last: usize },
    Open(Range<i128>),
    Save(Range<i128>),
}

pub(super) fn packets(count: u32) -> String {
    let unit = if count == 1 { "packet" } else { "packets" };
    format!("{count} {unit}")
}

impl Panel {
    pub(super) fn local_recording(&self) -> Option<&Arc<LocalPacketCapture>> {
        if self.comparison.is_some() {
            return None;
        }
        match self.loaded.as_ref()? {
            LoadedCapture::Local(capture) => Some(capture),
            LoadedCapture::Captured(recording) => recording.analysis.as_ref().ok(),
        }
    }

    pub(super) fn selected_local_bins(&self) -> Option<RangeInclusive<usize>> {
        if !self.timeline_expanded {
            return None;
        }
        let chart = self.local_recording()?.summary.timeline.as_ref()?;
        Some(chart.selection(self.timeline_range.clone())?.bins)
    }

    pub(super) fn local_interval(&self, capture: &LocalPacketCapture) -> Option<Range<i128>> {
        let selected = capture
            .summary
            .timeline
            .as_ref()?
            .selection(self.timeline_range.clone())?;
        (selected.totals.packets != 0).then_some(selected.bounds)
    }

    pub(super) fn timeline_view(
        &self,
        capture: &Arc<LocalPacketCapture>,
        idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<KeyedView> {
        let timeline = capture.summary.timeline.as_ref()?;
        let selected = timeline.selection(self.timeline_range.clone())?;
        let first = *selected.bins.start();
        let last = *selected.bins.end();
        let width = timeline.bucket_width_ns();
        let offset = |i: usize| seconds_text(width * i as u128);
        let mut fields = Vec::new();
        if self.timeline_expanded {
            let labels = timeline
                .buckets()
                .enumerate()
                .map(|(i, bin)| format!("+{} s · {}", offset(i), packets(bin.packets)))
                .collect::<Vec<_>>();
            let ends = (first..labels.len())
                .map(|i| format!("+{} s", offset(i + 1)))
                .collect::<Vec<_>>();
            let start_capture = capture.clone();
            let end_capture = capture.clone();
            let can_open = idle && selected.totals.packets > 0;
            fields.extend([
                text("width", format!("Bucket width {} s", seconds_text(width))),
                KeyedView::new(
                    "plot",
                    plot::view(
                        plot::Source::Local(capture.clone()),
                        self.timeline_metric,
                        selected.bins.clone(),
                        idle,
                        ctx,
                    ),
                ),
                KeyedView::new(
                    "hint",
                    TextBlock::new()
                        .font_size(12.)
                        .foreground(Color::rgb(177, 182, 191))
                        .text_wrapping(TextWrapping::Wrap)
                        .text("Click an interval or drag to select a range."),
                ),
                text("start-label", "Start interval"),
                KeyedView::new(
                    "start",
                    ComboBox::new()
                        .automation_name("Packet timeline intervals")
                        .items_source(labels)
                        .selected_index(Some(first))
                        .is_enabled(idle)
                        .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                            index.filter(|&index| index != first).map_or(
                                Message::ControlIdle,
                                |index| {
                                    message(Action::LocalTimeline(
                                        start_capture.clone(),
                                        Change::Pick(index..=index),
                                    ))
                                },
                            )
                        })),
                ),
                text("end-label", "Range ends at"),
                KeyedView::new(
                    format!("end-{first}"),
                    ComboBox::new()
                        .automation_name("Packet timeline range end")
                        .items_source(ends)
                        .selected_index(Some(last - first))
                        .is_enabled(idle)
                        .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                            index.and_then(|i| first.checked_add(i)).map_or(
                                Message::ControlIdle,
                                |last| {
                                    message(Action::LocalTimeline(
                                        end_capture.clone(),
                                        Change::End { first, last },
                                    ))
                                },
                            )
                        })),
                ),
                text(
                    "selected",
                    format!(
                        "Selected · {} · {} captured bytes",
                        packets(selected.totals.packets),
                        selected.totals.captured_bytes
                    ),
                ),
            ]);
            if let Some(times) = packet_interval_times(selected.bounds.clone(), &Local) {
                fields.push(text("time", format!("Selected interval · {times}")));
            }
            let source = capture.clone();
            let bins = selected.bins;
            fields.push(KeyedView::new(
                "review",
                Button::new()
                    .is_enabled(idle)
                    .on_click(ctx.callback(move |_| {
                        message(Action::LocalTimeline(
                            source.clone(),
                            Change::Review(bins.clone()),
                        ))
                    }))
                    .content("Review interval with OpenRouter…")
                    .tooltip_with(title_tools::below(
                        "Preview relative times and counts only. No packet contents or addresses.",
                    )),
            ));
            for (key, label, save) in [
                ("open", "Open interval in Wireshark", false),
                ("save", "Save capture excerpt…", true),
            ] {
                let source = capture.clone();
                let bounds = selected.bounds.clone();
                fields.push(KeyedView::new(
                    key,
                    Button::new()
                        .is_enabled(can_open)
                        .on_click(ctx.callback(move |_| {
                            let change = if save {
                                Change::Save(bounds.clone())
                            } else {
                                Change::Open(bounds.clone())
                            };
                            message(Action::LocalTimeline(source.clone(), change))
                        }))
                        .content(label),
                ));
            }
        }
        let source = capture.clone();
        Some(KeyedView::new(
            "local-timeline",
            Expander::new()
                .automation_name("Packet timeline")
                .automation_id("packet-timeline")
                .is_expanded(self.timeline_expanded)
                .on_is_expanded_changed(ctx.callback(move |expanded| {
                    message(Action::LocalTimeline(
                        source.clone(),
                        Change::Expanded(expanded),
                    ))
                }))
                .slots([
                    SlotView::new(
                        ExpanderSlot::Header,
                        Grid::new()
                            .element_ref(&self.timeline_anchor)
                            .children((TextBlock::new().text("Packet timeline"),)),
                    ),
                    SlotView::new(
                        ExpanderSlot::Content,
                        StackPanel::new().spacing(6.).keyed_children(fields),
                    ),
                ]),
        ))
    }
}

impl TerminalApp {
    pub(super) fn local_timeline_action(
        &mut self,
        capture: Arc<LocalPacketCapture>,
        change: Change,
        ctx: &ComponentContext<Self>,
    ) {
        let panel = &mut self.packet_capture;
        if !panel
            .local_recording()
            .is_some_and(|current| Arc::ptr_eq(current, &capture))
        {
            return;
        }
        let Some(timeline) = &capture.summary.timeline else {
            return;
        };
        match change {
            Change::Expanded(expanded) => panel.timeline_expanded = expanded,
            _ if !panel.timeline_expanded => (),
            Change::Metric(metric) => panel.timeline_metric = metric,
            Change::Review(range) => {
                if panel.selected_local_bins().as_ref() == Some(&range)
                    && let Some(evidence) = review::preview(&capture, range)
                {
                    self.review_packets_with_openrouter(evidence, ctx);
                }
            }
            Change::Pick(bins) => {
                if let Some(selection) = timeline.selection(Some(bins)) {
                    panel.timeline_range = Some(selection.bins);
                }
            }
            Change::End { first, last } => {
                if let Some(current) = timeline.selection(panel.timeline_range.clone())
                    && *current.bins.start() == first
                    && let Some(selection) = timeline.selection(Some(first..=last))
                {
                    panel.timeline_range = Some(selection.bins);
                }
            }
            Change::Open(bounds) | Change::Save(bounds)
                if panel.local_interval(&capture).as_ref() != Some(&bounds) => {}
            Change::Open(bounds) => self.open_packet_viewer(
                capture.path.clone(),
                Some(WiresharkFilter::Interval(bounds)),
                ctx,
            ),
            Change::Save(bounds) => {
                self.save_capture_excerpt(move || capture.prepare_excerpt(bounds), ctx)
            }
        }
    }
}
