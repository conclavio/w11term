use super::*;
use w11term::ssh::health::PacketProblems;

mod compare;
mod markdown;
mod quick;
mod range;
pub use range::RangeNavigation;
mod review;
use compare::Readings;
pub(super) use markdown::Report;
pub(super) use review::review_evidence;

const SELECTOR: &str = "SSH Health history interval";
const PACKET_NOTE: &str = "Error and drop peaks are the largest increases between consecutive samples, measured separately for each counter.";

pub(super) fn view(
    loaded: &Loaded,
    inspection: Inspection,
    export_idle: bool,
    (visit, source): (&Arc<()>, Option<logs::Origin>),
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let intervals: Vec<_> = loaded.doc.window.intervals().collect();
    let labels: Vec<_> = intervals
        .iter()
        .map(|&(age, slot)| {
            let mut label = interval_label(age, slot.and_then(|slot| slot.last_sampled_at));
            if let Some(increase) = slot.and_then(|slot| slot.oom_increase) {
                label.push_str(&format!(" · {} OOM kills", increase.kills));
            }
            label
        })
        .collect();
    let slot = |index| {
        intervals
            .get(index)
            .and_then(|&(_, slot)| slot)
            .map(Arc::as_ref)
    };
    let current = slot(inspection.selected);
    let baseline = inspection.baseline.and_then(slot);
    let changes_only = baseline.is_some() && inspection.changes_only;
    let content = if current.is_some() || baseline.is_some() {
        measurements([baseline, current], changes_only)
    } else {
        caption("No readings were recorded in this interval.").into()
    };
    let summary = range::Summary::new(&loaded.doc.window, inspection, &loaded.charted());
    let oom = current.and_then(|slot| slot.oom_increase).map_or_else(
        || {
            if summary.is_some() {
                return View::empty();
            }
            intervals
                .iter()
                .rposition(|(_, slot)| slot.is_some_and(|slot| slot.oom_increase.is_some()))
                .map_or_else(View::empty, |index| {
                    let visit = visit.clone();
                    Button::new()
                        .horizontal_alignment(HorizontalAlignment::Left)
                        .style(ButtonStyle::Subtle)
                        .on_click(ctx.callback(move |_| {
                            Message::Health(Action::SavedHistoryInterval(
                                visit.clone(),
                                Pick::single(index),
                            ))
                        }))
                        .content("Jump to last OOM increase")
                })
        },
        |increase| {
            let range = increase
                .range()
                .map_or_else(View::empty, |range| inventory::range_caption(range).into());
            StackPanel::new().children((
                caption(&format!("Observed kernel OOM kills · {}", increase.kills)),
                range,
                source.map_or_else(View::empty, |source| {
                    logs::oom_button(source, inspection.selected, visit, ctx)
                }),
            ))
        },
    );
    let interval_visit = visit.clone();
    let review_visit = visit.clone();
    let review = loaded.interval_review(inspection);
    let review_label = if inspection.full_range && baseline.is_some() {
        "Review full range with OpenRouter…"
    } else if baseline.is_some() {
        "Review interval comparison with OpenRouter…"
    } else {
        "Review interval with OpenRouter…"
    };
    let selector = ComboBox::new()
        .automation_name(SELECTOR)
        .horizontal_alignment(HorizontalAlignment::Stretch)
        .items_source(labels)
        .selected_index(Some(inspection.selected))
        .on_selection_changed(ctx.callback(move |index: Option<usize>| {
            index.map_or(Message::ControlIdle, |index| {
                Message::Health(Action::SavedHistoryInterval(
                    interval_visit.clone(),
                    Pick::single(index),
                ))
            })
        }));
    StackPanel::new().spacing(5.0).children((
        Grid::new()
            .columns([
                GridLength::STAR,
                GridLength::Auto,
                GridLength::Auto,
                GridLength::Auto,
            ])
            .column_spacing(5.0)
            .children((
                selector,
                peaks::button(&loaded.peaks, visit, ctx),
                StackPanel::new()
                    .grid_column(2)
                    .orientation(Orientation::Horizontal)
                    .children((
                        baseline_button(baseline.is_some(), current.is_some(), visit, ctx),
                        quick::menu(
                            inspection,
                            std::array::from_fn(|i| slot(i).is_some()),
                            visit,
                            ctx,
                        ),
                    )),
                title_tools::button(review_label)
                    .grid_column(3)
                    .width(32.0)
                    .height(32.0)
                    .is_enabled(export_idle && current.is_some())
                    .on_click(ctx.callback(move |_| {
                        Message::Health(Action::ReviewSavedHistoryInterval(
                            review_visit.clone(),
                            review,
                        ))
                    }))
                    .content(
                        FontIcon::new()
                            .glyph("\u{e8f2}")
                            .tooltip_with(title_tools::below(if current.is_none() {
                                "Select an interval with readings first"
                            } else {
                                review_label
                            })),
                    ),
            )),
        timeline::view(loaded, inspection, visit, ctx),
        processes::review_option(loaded, review, visit, ctx),
        baseline.map_or_else(
            || range::back(loaded.return_range, visit, ctx),
            |_| comparison_tools(inspection, export_idle, visit, ctx),
        ),
        summary.map_or_else(View::empty, |range| range.view(review, visit, ctx)),
        source.map_or_else(View::empty, |source| {
            logs::button(source, &loaded.doc.window, inspection, visit, ctx)
        }),
        oom,
        content,
    ))
}

fn comparison_tools(
    inspection: Inspection,
    export_idle: bool,
    visit: &Arc<()>,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let filter_visit = visit.clone();
    let range_visit = visit.clone();
    let export_visit = visit.clone();
    let label = "Export interval comparison as Markdown…";
    Grid::new()
        .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
        .column_spacing(4.)
        .children((
            CheckBox::new()
                .automation_name("Changes only")
                .is_checked(inspection.changes_only)
                .on_is_checked_changed(ctx.callback(move |enabled| {
                    Message::Health(Action::SavedHistoryChangesOnly(
                        filter_visit.clone(),
                        enabled,
                    ))
                }))
                .content("Changes only"),
            CheckBox::new()
                .grid_column(1)
                .automation_name("Full range")
                .is_checked(inspection.full_range)
                .on_is_checked_changed(ctx.callback(move |enabled| {
                    Message::Health(Action::SavedHistoryFullRange(range_visit.clone(), enabled))
                }))
                .content(TextBlock::new().text("Full range").tooltip_with(title_tools::below("Include plotted readings between both markers in the summary, export and analysis preview"))),
            title_tools::button(label)
                .grid_column(2)
                .width(32.0)
                .height(32.0)
                .is_enabled(export_idle)
                .on_click(ctx.callback(move |_| {
                    Message::Health(Action::ExportSavedHistoryIntervals(export_visit.clone()))
                }))
                .content(
                    FontIcon::new()
                        .glyph("\u{e72d}")
                        .tooltip_with(title_tools::below(label)),
                ),
        ))
}

fn baseline_button(
    pinned: bool,
    sampled: bool,
    visit: &Arc<()>,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let (label, glyph) = if pinned {
        ("Clear interval baseline", "\u{e77a}")
    } else {
        ("Use interval as baseline", "\u{e718}")
    };
    let visit = visit.clone();
    title_tools::button(label)
        .width(32.0)
        .height(32.0)
        .is_enabled(pinned || sampled)
        .on_click(
            ctx.callback(move |_| {
                Message::Health(Action::ToggleSavedHistoryBaseline(visit.clone()))
            }),
        )
        .content(
            FontIcon::new()
                .glyph(glyph)
                .tooltip_with(title_tools::below(format!(
                    "{label} · Drag across a chart to compare intervals"
                ))),
        )
}

pub(super) fn interval_label(age: u64, timestamp: Option<DateTime<FixedOffset>>) -> String {
    let offset = if age == 0 {
        "Latest".into()
    } else {
        format!("{age} s before latest")
    };
    let time = timestamp.map_or_else(
        || "No sample".into(),
        |time| {
            time.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M:%S %:z")
                .to_string()
        },
    );
    format!("{offset} · {time}")
}

fn sample_stamp(time: DateTime<FixedOffset>) -> String {
    time.with_timezone(&chrono::Local)
        .format("%Y-%m-%d %H:%M:%S%.3f %:z")
        .to_string()
}

fn measurements([before, after]: [Option<&Slot>; 2], changes_only: bool) -> View {
    let stamp = |slot: &Slot| slot.last_sampled_at.map(sample_stamp);
    let summary = [
        KeyedView::new(
            "baseline",
            before.and_then(stamp).map_or_else(View::empty, |time| {
                caption(&format!("Baseline · {time}")).into()
            }),
        ),
        KeyedView::new(
            "sample",
            after.and_then(stamp).map_or_else(
                || caption("No readings were recorded in this interval."),
                |time| caption(&format!("Last sample in interval · {time}")),
            ),
        ),
        KeyedView::new(
            "peak-label",
            caption(if before.is_some() {
                "Interval peak comparison"
            } else {
                "Peak readings during this interval"
            }),
        ),
    ];
    let data = Readings::new([before, after], changes_only);
    let mode = data.mode;
    let totals = data.totals.into_iter().map(|(name, pair)| {
        let value = mode.percent(pair);
        KeyedView::new(name, caption(&format!("{name} · {value}")))
    });
    let pressure = data.pressure.into_iter().map(|(name, pair)| {
        let value = mode.pressure(pair);
        KeyedView::new(name, caption(&format!("{name} · {value}")))
    });
    let activity = data.activity.into_iter().map(|(metric, pair)| {
        let name = metric.label();
        let value = mode.activity(metric, pair);
        KeyedView::new(name, caption(&format!("{name} · {value}")))
    });
    let links = rows("Network traffic", data.links, move |(id, pair)| {
        let name = display(&String::from_utf8_lossy(&id.name));
        detail(&link_title(id, &name), &mode.link(*pair))
    });
    let devices = rows("Block devices", data.devices, move |(id, pair)| {
        let name = display(&String::from_utf8_lossy(&id.name));
        detail(&disk_title(id, &name), &mode.device(*pair))
    });
    let cores = rows("Logical CPUs", data.cores, move |(id, pair)| {
        caption(&format!("CPU {id} · {}", mode.percent(*pair))).into()
    });
    let mut readings: Vec<_> = totals
        .chain(activity)
        .chain(pressure)
        .chain([links, devices, cores].into_iter().flatten())
        .collect();
    if changes_only && readings.is_empty() {
        readings.push(KeyedView::new(
            "no-changes",
            caption("No differences in the readings"),
        ));
    }
    StackPanel::new()
        .spacing(3.0)
        .keyed_children(summary.into_iter().chain(readings))
}

fn rows<T: 'static>(
    heading: &'static str,
    data: Arc<[T]>,
    view: impl Fn(&T) -> View + 'static,
) -> Option<KeyedView> {
    (!data.is_empty()).then(|| {
        KeyedView::new(
            heading,
            StackPanel::new()
                .spacing(3.0)
                .children((TextBlock::new().text(heading), chart_rows(data, view))),
        )
    })
}
