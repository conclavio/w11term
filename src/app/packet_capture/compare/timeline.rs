use super::*;

const CHART_HEIGHT: f64 = 48.0;
const SIDE_LABELS: [&str; 2] = ["Before", "After"];

impl Comparison {
    pub(super) fn selected_timeline_range(&self) -> Option<RangeInclusive<usize>> {
        self.timeline_range.clone().or_else(|| {
            let peak = self.model.timeline.as_ref()?.peak_index()?;
            Some(peak..=peak)
        })
    }

    pub(super) fn selected_timeline_label(&self) -> Option<String> {
        self.model
            .timeline
            .as_ref()?
            .offset_range(self.selected_timeline_range()?)
            .map(interval_label)
    }

    pub(super) fn timeline_view(
        &self,
        idle: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<KeyedView> {
        let timeline = self.model.timeline.as_ref()?;
        let mut fields = Vec::new();
        if self.timeline_expanded {
            let selected = self.selected_timeline_range()?;
            let first = *selected.start();
            let last = *selected.end();
            let interval_count = last - first + 1;
            let intervals: Vec<_> = (0..timeline.buckets.len())
                .filter_map(|index| timeline.offset_interval(index))
                .map(interval_label)
                .collect();
            let peak = timeline
                .buckets
                .iter()
                .flat_map(|bucket| [bucket.before, bucket.after])
                .flatten()
                .map(|bucket| bucket.packets)
                .max()
                .unwrap_or(1);
            fields.extend([
                text(
                    "alignment",
                    if timeline.uses_recorded_origins {
                        "Elapsed time from the recorded capture origins"
                    } else {
                        "Elapsed time from each file's first timestamped record"
                    },
                ),
                text(
                    "bucket-width",
                    format!(
                        "Interval width {} s",
                        seconds_text(timeline.bucket_width_ns as u128)
                    ),
                ),
                text(
                    "before",
                    format!(
                        "Before · {} of {} packets timestamped",
                        self.model.before.timestamped_packets, self.model.before.packets
                    ),
                ),
                KeyedView::new(
                    "before-chart",
                    chart(
                        "Before packet timeline chart",
                        timeline
                            .buckets
                            .iter()
                            .map(|bucket| bucket.before.map(|counts| counts.packets)),
                        timeline.buckets.len(),
                        peak,
                        &selected,
                        Color::rgb(96, 165, 230),
                    ),
                ),
                text(
                    "after",
                    format!(
                        "After · {} of {} packets timestamped",
                        self.model.after.timestamped_packets, self.model.after.packets
                    ),
                ),
                KeyedView::new(
                    "after-chart",
                    chart(
                        "After packet timeline chart",
                        timeline
                            .buckets
                            .iter()
                            .map(|bucket| bucket.after.map(|counts| counts.packets)),
                        timeline.buckets.len(),
                        peak,
                        &selected,
                        Color::rgb(120, 193, 152),
                    ),
                ),
            ]);
            let revision = Arc::clone(&self.revision);
            fields.push(text("range-start-label", "Start interval"));
            fields.push(KeyedView::new(
                "interval",
                ComboBox::new()
                    .automation_name("Compared timeline intervals")
                    .items_source(intervals)
                    .selected_index(Some(first))
                    .is_enabled(idle)
                    .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                        index.map_or(Message::ControlIdle, |index| {
                            message(Action::Comparison(
                                revision.clone(),
                                Change::TimelineInterval(index),
                            ))
                        })
                    })),
            ));
            let end_boundaries: Vec<_> = (first..timeline.buckets.len())
                .filter_map(|index| timeline.offset_interval(index))
                .map(|interval| format!("{} s", signed_seconds(interval.end)))
                .collect();
            let revision = Arc::clone(&self.revision);
            fields.push(text("range-end-label", "Range ends at"));
            fields.push(KeyedView::new(
                format!("range-end-{first}"),
                ComboBox::new()
                    .automation_name("Compared timeline range end")
                    .items_source(end_boundaries)
                    .selected_index(Some(last - first))
                    .is_enabled(idle)
                    .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                        index.map_or(Message::ControlIdle, |index| {
                            message(Action::Comparison(
                                revision.clone(),
                                Change::TimelineEnd {
                                    first,
                                    last: first + index,
                                },
                            ))
                        })
                    })),
            ));
            let can_compare =
                timeline.before_origin_unix_ns.is_some() && timeline.after_origin_unix_ns.is_some();
            let revision = Arc::clone(&self.revision);
            let comparison_range = selected.clone();
            fields.push(KeyedView::new(
                "compare-elapsed",
                Button::new()
                    .is_enabled(
                        idle && can_compare
                            && self
                                .elapsed_model
                                .as_ref()
                                .is_none_or(|(range, _)| range != &selected),
                    )
                    .on_click(ctx.callback(move |_| {
                        message(Action::Comparison(
                            revision.clone(),
                            Change::CompareElapsed(comparison_range.clone()),
                        ))
                    }))
                    .content("Compare selected interval"),
            ));
            if !can_compare {
                fields.push(text(
                    "compare-elapsed-unavailable",
                    "Both captures need timestamped records to compare an elapsed interval.",
                ));
            }
            for (side, label) in SIDE_LABELS.into_iter().enumerate() {
                let observation = timeline.observe_range(side, selected.clone());
                let has_packets = observation
                    .as_ref()
                    .is_some_and(|observed| observed.totals.packets != 0);
                let detail = observation.map_or_else(
                    || "Outside timestamped coverage".to_owned(),
                    |observed| {
                        let mut detail = format!(
                            "{} packets · {} captured bytes",
                            observed.totals.packets, observed.totals.captured_bytes
                        );
                        if observed.covered_buckets < interval_count {
                            detail.push_str(&format!(
                                " · {} of {interval_count} intervals with timestamped coverage",
                                observed.covered_buckets
                            ));
                        }
                        detail
                    },
                );
                let revision = Arc::clone(&self.revision);
                let range = selected.clone();
                fields.push(text(
                    &format!("count-{side}"),
                    format!("{label} interval · {detail}"),
                ));
                if let Some(times) = self
                    .source_interval(side, selected.clone())
                    .and_then(|range| packet_interval_times(range, &chrono::Local))
                {
                    fields.push(text(
                        &format!("interval-time-{side}"),
                        format!("{label} local time · {times}"),
                    ));
                }
                fields.push(KeyedView::new(
                    format!("open-{side}"),
                    Button::new()
                        .is_enabled(idle && has_packets)
                        .on_click(ctx.callback(move |_| {
                            message(Action::Comparison(
                                revision.clone(),
                                Change::OpenTimelineInterval(side, range.clone()),
                            ))
                        }))
                        .content(format!("Open {label} interval in Wireshark")),
                ));
                let revision = Arc::clone(&self.revision);
                let range = selected.clone();
                fields.push(KeyedView::new(
                    format!("save-{side}"),
                    Button::new()
                        .is_enabled(idle && has_packets)
                        .on_click(ctx.callback(move |_| {
                            message(Action::Comparison(
                                revision.clone(),
                                Change::SaveTimelineExcerpt(side, range.clone()),
                            ))
                        }))
                        .content(format!("Save {label} excerpt…")),
                ));
            }
            let can_use_both = idle && self.both_intervals(Some(&selected)).is_some();
            let both_action = |change: Change| {
                let revision = Arc::clone(&self.revision);
                ctx.callback(move |_| message(Action::Comparison(revision.clone(), change.clone())))
            };
            let both = BothSelection::Timeline(selected);
            fields.push(KeyedView::new(
                "paired-interval-actions",
                StackPanel::new()
                    .orientation(Orientation::Horizontal)
                    .spacing(8.0)
                    .children((
                        Button::new()
                            .is_enabled(can_use_both)
                            .on_click(both_action(Change::OpenBoth(both.clone())))
                            .content("Open both intervals in Wireshark"),
                        Button::new()
                            .is_enabled(can_use_both)
                            .on_click(both_action(Change::SaveBoth(both)))
                            .content("Save both interval excerpts…"),
                    )),
            ));
        }
        let revision = Arc::clone(&self.revision);
        Some(KeyedView::new(
            "elapsed-timeline",
            Expander::new()
                .automation_name("Elapsed packet timeline")
                .automation_id("comparison-packet-timeline")
                .is_expanded(self.timeline_expanded)
                .on_is_expanded_changed(ctx.callback(move |expanded| {
                    message(Action::Comparison(
                        revision.clone(),
                        Change::TimelineExpanded(expanded),
                    ))
                }))
                .slots([
                    SlotView::new(
                        ExpanderSlot::Header,
                        Grid::new()
                            .element_ref(&self.timeline_anchor)
                            .children((TextBlock::new().text("Elapsed packet timeline"),)),
                    ),
                    SlotView::new(
                        ExpanderSlot::Content,
                        StackPanel::new().spacing(6.0).keyed_children(fields),
                    ),
                ]),
        ))
    }
}

pub(super) fn interval_label(interval: Range<i128>) -> String {
    format!(
        "{} to {} s",
        signed_seconds(interval.start),
        signed_seconds(interval.end),
    )
}

fn signed_seconds(ns: i128) -> String {
    let sign = if ns < 0 { "-" } else { "+" };
    format!("{sign}{}", seconds_text(ns.unsigned_abs()))
}

fn chart(
    name: &str,
    counts: impl Iterator<Item = Option<u32>>,
    intervals: usize,
    peak: u32,
    selected: &RangeInclusive<usize>,
    bar_color: Color,
) -> View {
    let cells = counts.enumerate().map(|(column, count)| {
        let background = match (count.is_some(), selected.contains(&column)) {
            (true, true) => Color::rgb(74, 76, 90),
            (true, false) => Color::rgb(44, 44, 48),
            (false, true) => Color::rgb(51, 51, 57),
            (false, false) => Color::rgb(29, 29, 31),
        };
        let cell = Border::new()
            .grid_column(column as i32)
            .background(background);
        let cell = if let Some(count) = count.filter(|&count| count != 0) {
            cell.content(
                Border::new()
                    .vertical_alignment(VerticalAlignment::Bottom)
                    .height((f64::from(count) / f64::from(peak) * CHART_HEIGHT).max(1.0))
                    .background(bar_color),
            )
        } else {
            cell.into()
        };
        KeyedView::new(column.to_string(), cell)
    });
    Border::new()
        .height(CHART_HEIGHT)
        .automation_name(name)
        .content(
            Grid::new()
                .columns((0..intervals).map(|_| GridLength::Star(1.0)))
                .column_spacing(1.0)
                .keyed_children(cells),
        )
}
