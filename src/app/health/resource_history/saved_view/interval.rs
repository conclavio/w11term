use super::*;

const SELECTOR: &str = "SSH Health history interval";

pub(super) fn view(
    window: &Window,
    selected: usize,
    peaks: &Arc<[peaks::Jump]>,
    visit: &Arc<()>,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let intervals: Vec<_> = window.intervals().collect();
    let labels: Vec<_> = intervals
        .iter()
        .map(|&(age, slot)| interval_label(age, slot.and_then(|slot| slot.last_sampled_at)))
        .collect();
    let content = intervals
        .get(selected)
        .and_then(|(_, slot)| *slot)
        .map_or_else(
            || caption("No readings were recorded in this interval.").into(),
            |slot| measurements(slot),
        );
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
            .columns([GridLength::STAR, GridLength::Auto])
            .column_spacing(5.0)
            .children((selector, peaks::button(peaks, visit, ctx))),
        content,
    ))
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

fn measurements(slot: &Slot) -> View {
    let stamp = slot.last_sampled_at.map_or_else(View::empty, |sample| {
        let time = sample
            .with_timezone(&chrono::Local)
            .format("%Y-%m-%d %H:%M:%S%.3f %:z");
        caption(&format!("Last sample in interval · {time}")).into()
    });
    let summary = [
        KeyedView::new("sample", stamp),
        KeyedView::new("peak-label", caption("Peak readings during this interval")),
        KeyedView::new("cpu", percentage("Total CPU", slot.total)),
        KeyedView::new("ram", percentage("RAM used", slot.memory.ram)),
        KeyedView::new("swap", percentage("Swap used", slot.memory.swap)),
    ];
    let pressure = pressure::METRICS
        .into_iter()
        .zip(slot.pressure)
        .filter_map(|(name, value)| {
            let value = pressure_percent(u64::from(value?));
            Some(KeyedView::new(name, caption(&format!("{name} · {value}"))))
        });
    let links = rows(
        "Network traffic",
        slot.network
            .iter()
            .map(|(id, rates)| (id.clone(), *rates))
            .collect(),
        |(id, (receive, transmit))| {
            let name = display(&String::from_utf8_lossy(&id.name));
            detail(
                &link_title(id, &name),
                &format!("RX {}/s · TX {}/s", bytes(*receive), bytes(*transmit)),
            )
        },
    );
    let devices = rows(
        "Block devices",
        slot.block
            .iter()
            .map(|(id, usage)| (id.clone(), *usage))
            .collect(),
        |(id, usage)| {
            let name = display(&String::from_utf8_lossy(&id.name));
            detail(
                &disk_title(id, &name),
                &format!(
                    "{}% busy · Read {}/s · Write {}/s",
                    usage.busy_percent,
                    bytes(usage.read_bytes_per_second),
                    bytes(usage.write_bytes_per_second),
                ),
            )
        },
    );
    let cores = rows(
        "Logical CPUs",
        slot.cores
            .iter()
            .map(|(&id, &percent)| (id, percent))
            .collect(),
        |(id, percent)| percentage(&format!("CPU {id}"), Some(*percent)).into(),
    );
    StackPanel::new().spacing(3.0).keyed_children(
        summary
            .into_iter()
            .chain(pressure)
            .chain([links, devices, cores].into_iter().flatten()),
    )
}

fn percentage(name: &str, value: Option<u8>) -> TextBlock {
    let value = value.map_or_else(|| "Unavailable".into(), |percent| format!("{percent}%"));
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
