//! Ranked resources for one measured finding, kept local to this report.
use super::*;
use w11term::triage_comparison::{MetricIntervals, ResourcePeak};

pub(super) const PAGE: usize = 8;

#[derive(Clone, Copy)]
pub enum ListAction {
    Expand(bool),
    Page { from: usize, to: usize },
    Inspect(usize),
}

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
        match action {
            ListAction::Expand(show) => {
                source.peak_page = show.then_some(source.peak_page.unwrap_or(0));
            }
            ListAction::Page { from, to } => {
                if source.peak_page == Some(from) && to < peaks.len().div_ceil(PAGE) {
                    source.peak_page = Some(to);
                }
            }
            ListAction::Inspect(index) => {
                if source.peak_page == Some(index / PAGE)
                    && let Some(peak) = peaks.get(index)
                {
                    let (interval, line) = (peak.interval, peak.stdout_line);
                    self.inspect_reading(owner, interval, Some(line));
                }
            }
        }
    }
}

pub(super) fn view(
    timeline: &Arc<FindingTimeline>,
    probe: &str,
    metric: &MetricIntervals<'_>,
    page: Option<usize>,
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
        headers: [kind, "Peak", "Interval"],
        page,
        count: peaks.len(),
    }.view(ctx, move |action| message(Action::PeakList(owner.clone(),action)), |index| {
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

pub(super) struct Table {
    pub peaks: bool,
    pub title: &'static str,
    pub heading: String,
    pub headers: [&'static str; 3],
    pub page: Option<usize>,
    pub count: usize,
}

pub(super) struct Entry {
    pub cells: [String; 3],
    pub label: String,
    pub selected: bool,
}

impl Table {
    pub(super) fn view(
        self,
        ctx: &ViewContext<TerminalApp>,
        event: impl Fn(ListAction) -> Message + Clone + 'static,
        entry: impl Fn(usize) -> Entry,
    ) -> KeyedView {
        let Self {
            peaks,
            title,
            heading,
            headers,
            page,
            count,
        } = self;
        let click = |action| {
            let event = event.clone();
            ctx.callback(move |_| event(action))
        };
        let mut fields = Vec::new();
        if let Some(page) = page {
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
            fields.push(KeyedView::new("headers", row(headers, true, false, peaks)));
            for index in first..end {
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
                .is_expanded(page.is_some())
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
