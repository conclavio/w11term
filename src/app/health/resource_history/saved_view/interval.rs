use super::*;

mod compare;
use compare::{Unit, paired};

const SELECTOR: &str = "SSH Health history interval";

pub(super) fn view(
    window: &Window,
    selected: usize,
    baseline: Option<usize>,
    peaks: &Arc<[peaks::Jump]>,
    visit: &Arc<()>,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let intervals: Vec<_> = window.intervals().collect();
    let labels: Vec<_> = intervals
        .iter()
        .map(|&(age, slot)| interval_label(age, slot.and_then(|slot| slot.last_sampled_at)))
        .collect();
    let slot = |index| {
        intervals
            .get(index)
            .and_then(|&(_, slot)| slot)
            .map(Arc::as_ref)
    };
    let current = slot(selected);
    let baseline = baseline.and_then(slot);
    let content = if current.is_some() || baseline.is_some() {
        measurements([baseline, current])
    } else {
        caption("No readings were recorded in this interval.").into()
    };
    let interval_visit = visit.clone();
    let selector = ComboBox::new()
        .automation_name(SELECTOR)
        .horizontal_alignment(HorizontalAlignment::Stretch)
        .items_source(labels)
        .selected_index(Some(selected))
        .on_selection_changed(ctx.callback(move |index: Option<usize>| {
            index.map_or(Message::ControlIdle, |index| {
                Message::Health(Action::SavedHistoryInterval(interval_visit.clone(), index))
            })
        }));
    StackPanel::new().spacing(5.0).children((
        Grid::new()
            .columns([GridLength::STAR, GridLength::Auto, GridLength::Auto])
            .column_spacing(5.0)
            .children((
                selector,
                peaks::button(peaks, visit, ctx),
                baseline_button(baseline.is_some(), current.is_some(), visit, ctx),
            )),
        content,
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
        .grid_column(2)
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
                .tooltip_with(title_tools::below(label)),
        )
}

fn interval_label(age: u64, timestamp: Option<DateTime<FixedOffset>>) -> String {
    let offset = if age == 0 {
        "Latest".into()
    } else {
        format!("{age} s before latest")
    };
    let time = timestamp.map_or_else(
        || "No sample".into(),
        |time| {
            time.with_timezone(&chrono::Local)
                .format("%H:%M:%S %:z")
                .to_string()
        },
    );
    format!("{offset} · {time}")
}

fn measurements([before, after]: [Option<&Slot>; 2]) -> View {
    let compare = before.is_some();
    let stamp = |slot: &Slot| {
        slot.last_sampled_at.map(|sample| {
            sample
                .with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M:%S%.3f %:z")
                .to_string()
        })
    };
    let summary_row = |name, measurement: fn(&Slot) -> Option<u8>| {
        percentage(
            name,
            [before.and_then(measurement), after.and_then(measurement)],
            compare,
        )
    };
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
            caption(if compare {
                "Interval peak comparison"
            } else {
                "Peak readings during this interval"
            }),
        ),
        KeyedView::new("cpu", summary_row("Total CPU", |slot| slot.total)),
        KeyedView::new("ram", summary_row("RAM used", |slot| slot.memory.ram)),
        KeyedView::new("swap", summary_row("Swap used", |slot| slot.memory.swap)),
    ];
    let values =
        |slot: Option<&Slot>| slot.map_or([None; pressure::METRICS.len()], |slot| slot.pressure);
    let pressure = pressure::METRICS
        .into_iter()
        .zip(values(before).into_iter().zip(values(after)))
        .filter(|(_, (before, after))| before.is_some() || after.is_some())
        .map(|(name, (before, after))| {
            let value = Unit::Pressure.reading([before, after], compare);
            KeyedView::new(name, caption(&format!("{name} · {value}")))
        });
    let links = rows(
        "Network traffic",
        paired(
            before.map(|slot| &slot.network),
            after.map(|slot| &slot.network),
        ),
        move |(id, pair)| {
            let name = display(&String::from_utf8_lossy(&id.name));
            let rx = Unit::Throughput.reading(pair.map(|rates| rates.map(|(rx, _)| rx)), compare);
            let tx = Unit::Throughput.reading(pair.map(|rates| rates.map(|(_, tx)| tx)), compare);
            detail(&link_title(id, &name), &format!("RX {rx} · TX {tx}"))
        },
    );
    let devices = rows(
        "Block devices",
        paired(
            before.map(|slot| &slot.block),
            after.map(|slot| &slot.block),
        ),
        move |(id, pair)| {
            let name = display(&String::from_utf8_lossy(&id.name));
            let busy = Unit::Percent.reading(
                pair.map(|value| value.map(|usage| usage.busy_percent)),
                compare,
            );
            let read = Unit::Throughput.reading(
                pair.map(|value| value.map(|usage| usage.read_bytes_per_second)),
                compare,
            );
            let write = Unit::Throughput.reading(
                pair.map(|value| value.map(|usage| usage.write_bytes_per_second)),
                compare,
            );
            let busy = if compare {
                format!("Busy {busy}")
            } else {
                format!("{busy} busy")
            };
            detail(
                &disk_title(id, &name),
                &format!("{busy} · Read {read} · Write {write}"),
            )
        },
    );
    let cores = rows(
        "Logical CPUs",
        paired(
            before.map(|slot| &slot.cores),
            after.map(|slot| &slot.cores),
        ),
        move |(id, pair)| percentage(&format!("CPU {id}"), *pair, compare).into(),
    );
    StackPanel::new().spacing(3.0).keyed_children(
        summary
            .into_iter()
            .chain(pressure)
            .chain([links, devices, cores].into_iter().flatten()),
    )
}

fn percentage(name: &str, pair: [Option<u8>; 2], compare: bool) -> TextBlock {
    let value = Unit::Percent.reading(pair, compare);
    caption(&format!("{name} · {value}"))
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
