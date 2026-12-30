//! Ranked resources for one measured finding, kept local to this report.
use super::*;
use w11term::triage_comparison::{MetricIntervals, ResourcePeak, ResourceTable};

mod list;
use list::PAGE;
pub use list::{ListAction, Ranking};
pub(super) use list::{ListPosition, ListState};

impl Panel {
    pub(in crate::app::triage) fn peak_list(
        &mut self,
        owner: &Weak<FindingTimeline>,
        action: ListAction,
    ) {
        if !matches!(
            self.report_selection(),
            Some((_, _, Some(Focus::Finding { .. })))
        ) || self.search.is_some()
        {
            return;
        }
        let Some(source) = &mut self.source else {
            return;
        };
        let Some(timeline) = &source.timeline else {
            return;
        };
        if !owner.ptr_eq(&Arc::downgrade(timeline)) {
            return;
        }
        let peaks = timeline.resource_peaks();
        if peaks.len() < 2 {
            return;
        }
        if let ListAction::Copy(target) = action {
            source
                .peak_list
                .copy(&target, timeline, ResourceTable::Peaks);
        } else if let Some(index) = source.peak_list.update(action)
            && let Some(peak) = peaks.get(index)
        {
            let (interval, line) = (peak.interval, peak.stdout_line);
            self.inspect_reading(owner, interval, Some(line));
        }
    }
}

pub(super) fn view(
    timeline: &Arc<FindingTimeline>,
    probe: &str,
    metric: &MetricIntervals<'_>,
    state: &ListState,
    review: Option<View>,
    ctx: &ViewContext<TerminalApp>,
) -> Option<KeyedView> {
    let (title, kind) = match probe {
        "mpstat" => ("Peaks by CPU", "CPU"),
        "iostat" => ("Peaks by device", "Device"),
        "sar-dev" => ("Peaks by interface", "Interface"),
        _ => return None,
    };
    let peaks = timeline.resource_peaks();
    if peaks.len() < 2 {
        return None;
    }
    let owner = Arc::downgrade(timeline);
    Some(Table {
        peaks: true,
        title,
        heading: format!("{title} · {}", peaks.len()),
        comparison: None,
        headers: [kind, "Peak", "Interval"],
        format: metric.format(),
        state,
        review,
        total: peaks.len(),
    }.view(ctx, move |action| message(Action::PeakList(owner.clone(),action)), peaks.iter().map(|p| p.name.as_str()), |index| {
        let ResourcePeak { name, value, interval, observed, .. } = &peaks[index];
        let name = display_output(name);
        let value = metric.value_label(*value);
        let label = format!(
            "Inspect {kind} {name} · Peak {value} · Interval {interval} · {observed} of {} observed",
            metric.reported
        );
        Entry { cells: [name,value,interval.to_string()], label, selected: false }
    }))
}

pub(super) struct Table<'a> {
    pub peaks: bool,
    pub title: &'static str,
    pub heading: String,
    pub headers: [&'static str; 3],
    pub state: &'a ListState,
    pub format: w11term::triage_comparison::MetricFormat,
    pub review: Option<View>,
    pub total: usize,
    pub comparison: Option<&'a [w11term::triage_comparison::ResourceReading]>,
}

pub(super) struct Entry {
    pub cells: [String; 3],
    pub label: String,
    pub selected: bool,
}

impl Table<'_> {
    pub(super) fn view<'a>(
        self,
        ctx: &ViewContext<TerminalApp>,
        event: impl Fn(ListAction) -> Message + Clone + 'static,
        names: impl ExactSizeIterator<Item = &'a str>,
        entry: impl Fn(usize) -> Entry,
    ) -> KeyedView {
        let Self {
            peaks,
            title,
            heading,
            headers,
            state,
            total,
            review,
            format,
            comparison,
        } = self;
        let click = |action: ListAction| {
            let event = event.clone();
            ctx.callback(move |_| event(action.clone()))
        };
        let mut fields = Vec::new();
        if let Some(page) = state.page {
            let cpu = headers[0] == "CPU";
            let observed = names.len();
            let indices = state.indices(cpu, names, comparison);
            let count = indices.len();
            let toolbar: View = if total > PAGE {
                let change = event.clone();
                let hint = match headers[0] {
                    "CPU" => "CPU numbers, e.g. 2, 5-8",
                    "Device" => "Filter by device name",
                    _ => "Filter by interface name",
                };
                let label = if peaks {
                    format!("Filter {} peaks", headers[0])
                } else {
                    format!("Filter {title}")
                };
                TextBox::new()
                    .automation_name(label)
                    .placeholder_text(hint)
                    .text(state.query.as_ref())
                    .on_text_changed(ctx.callback(move |query| change(ListAction::Filter(query))))
                    .into()
            } else {
                TextBlock::new()
                    .text(format.measurement_label())
                    .text_wrapping(TextWrapping::Wrap)
                    .vertical_alignment(VerticalAlignment::Center)
                    .into()
            };
            let copy = if peaks {
                "Copy resource peaks"
            } else {
                "Copy interval resources"
            };
            fields.push(KeyedView::new(
                "tools",
                Grid::new()
                    .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
                    .column_spacing(4.0)
                    .children((
                        toolbar,
                        review.filter(|_| count > 0).unwrap_or_else(View::empty),
                        title_tools::button(copy)
                            .grid_column(2)
                            .is_enabled(count > 0)
                            .on_click(click(ListAction::Copy(state.ranking())))
                            .content(FontIcon::new().glyph("\u{e8c8}"))
                            .tooltip_with(title_tools::below(
                                "Copy all matching rows across pages as a plain-text table",
                            )),
                    )),
            ));
            if let Some(status) = &state.feedback {
                fields.push(KeyedView::new(
                    "copied",
                    TextBlock::new()
                        .text(status)
                        .font_size(12.0)
                        .text_wrapping(TextWrapping::Wrap),
                ));
            }
            if !state.query.trim().is_empty() {
                let summary = if count == 0 {
                    "No matching readings. Edit or clear the filter.".to_owned()
                } else {
                    format!("{count} of {observed} match")
                };
                fields.push(KeyedView::new(
                    "matches",
                    TextBlock::new()
                        .font_size(12.0)
                        .text(summary)
                        .text_wrapping(TextWrapping::Wrap),
                ));
            }
            if comparison.is_some() {
                let sort = event.clone();
                let label = "Largest changes first";
                fields.push(KeyedView::new(
                    "changes",
                    CheckBox::new()
                        .automation_name(label)
                        .is_checked(state.largest_changes)
                        .on_is_checked_changed(
                            ctx.callback(move |enabled| sort(ListAction::LargestChanges(enabled))),
                        )
                        .content(label)
                        .tooltip_with(title_tools::below(
                            "Rank increases and decreases by size. Missing baselines come last.",
                        )),
                ));
            }
            let first = page * PAGE;
            let end = (first + PAGE).min(count);
            if count > PAGE {
                let button = |name: &'static str, glyph: &'static str, to: usize, enabled: bool| {
                    title_tools::button(name)
                        .is_enabled(enabled)
                        .on_click(click(ListAction::Page { from: page, to }))
                        .content(FontIcon::new().glyph(glyph))
                        .tooltip_with(title_tools::below(name))
                };
                fields.push(KeyedView::new(
                    "pages",
                    StackPanel::new()
                        .orientation(Orientation::Horizontal)
                        .spacing(6.0)
                        .children((
                            button(
                                if peaks {
                                    "Previous peaks"
                                } else {
                                    "Previous resources"
                                },
                                "\u{e76b}",
                                page.saturating_sub(1),
                                first > 0,
                            ),
                            TextBlock::new()
                                .text(format!("{}–{end} of {}", first + 1, count))
                                .vertical_alignment(VerticalAlignment::Center),
                            button(
                                if peaks {
                                    "Next peaks"
                                } else {
                                    "Next resources"
                                },
                                "\u{e76c}",
                                page + 1,
                                end < count,
                            ),
                        )),
                ));
            }
            if count > 0 {
                fields.push(KeyedView::new("headers", row(headers, true, false, peaks)));
            }
            for &index in &indices[first..end] {
                let Entry {
                    cells,
                    label,
                    selected,
                } = entry(index);
                let content = row(cells.each_ref().map(String::as_str), false, selected, peaks);
                fields.push(KeyedView::new(
                    index,
                    health::process_button(
                        content,
                        label,
                        !selected,
                        click(ListAction::Inspect(index)),
                    ),
                ));
            }
        }
        KeyedView::new(
            if peaks {
                "resource-peaks"
            } else {
                "resource-readings"
            },
            Expander::new()
                .automation_name(title)
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .is_expanded(state.expanded())
                .on_is_expanded_changed(ctx.callback(move |show| event(ListAction::Expand(show))))
                .slots([
                    SlotView::new(ExpanderSlot::Header, TextBlock::new().text(heading)),
                    SlotView::new(
                        ExpanderSlot::Content,
                        StackPanel::new().spacing(2.0).keyed_children(fields),
                    ),
                ]),
        )
    }
}

fn row(values: [&str; 3], header: bool, selected: bool, peaks: bool) -> View {
    let cell = |index: usize| {
        let text = TextBlock::new()
            .grid_column(index as i32)
            .text(values[index])
            .text_trimming(TextTrimming::CharacterEllipsis)
            .horizontal_alignment(if index == 0 {
                HorizontalAlignment::Stretch
            } else {
                HorizontalAlignment::Right
            });
        if header {
            text.font_size(12.0)
                .font_weight(FontWeight::SEMI_BOLD)
                .foreground(Color::rgb(181, 201, 222))
        } else {
            text.font_size(13.0)
        }
    };
    Border::new()
        .background(if header {
            Color::rgb(42, 47, 54)
        } else if selected {
            Color::rgb(36, 66, 89)
        } else {
            Color::rgb(35, 37, 41)
        })
        .padding(Thickness::xy(6.0, 5.0))
        .content(
            Grid::new()
                .columns([
                    GridLength::Star(1.1),
                    GridLength::STAR,
                    if peaks {
                        GridLength::Pixel(56.0)
                    } else {
                        GridLength::STAR
                    },
                ])
                .column_spacing(6.0)
                .children((cell(0), cell(1), cell(2))),
        )
}
