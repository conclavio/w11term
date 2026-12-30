use super::*;
use w11term::ssh::health::{PressureSeries, PressureStalls};

const WINDOWS: [&str; 3] = ["10 s", "1 min", "5 min"];
const UNAVAILABLE: &str = "Pressure data unavailable";
pub(super) const METRICS: [&str; 5] = [
    PressureSeries::CpuSome.label(),
    PressureSeries::MemorySome.label(),
    PressureSeries::MemoryFull.label(),
    PressureSeries::IoSome.label(),
    PressureSeries::IoFull.label(),
];

fn readings(pressure: &PressureStalls) -> [Option<[f64; 3]>; METRICS.len()] {
    PressureSeries::ALL.map(|series| series.readings(pressure))
}

pub(super) fn ten_second_basis_points(pressure: &PressureStalls) -> [Option<u16>; METRICS.len()] {
    PressureSeries::ALL.map(|series| series.ten_second_basis_points(pressure))
}

pub(super) fn summary(pressure: &PressureStalls) -> String {
    if !pressure.available() {
        return UNAVAILABLE.into();
    }
    let short = |value: Option<[f64; 3]>| percent(value.map(|windows| windows[0]));
    format!(
        "10 s · CPU {} · Memory {} · I/O {}",
        short(pressure.cpu_some),
        short(pressure.memory.some),
        short(pressure.io.some)
    )
}

pub(super) fn view(
    pressure: &PressureStalls,
    history: &resource_history::Window,
    app: &TerminalApp,
    ctx: &ViewContext<TerminalApp>,
    links: Option<resource_history::Links<'_>>,
) -> View {
    let review = w11term::ssh::triage_intervals::PressureChecks::available(pressure)
        .map_or_else(View::empty, |checks| {
            OverviewChecks::Pressure(checks).button(app, ctx)
        });
    let current = table(pressure, review);
    match history.pressure_overview(links) {
        Some(history) => StackPanel::new().spacing(8.0).children((current, history)),
        None => current,
    }
}

fn table(pressure: &PressureStalls, review: View) -> View {
    let legend = "Some · at least one task stalled\nFull · all non-idle tasks stalled";
    if !pressure.available() {
        return caption("This Linux host did not report pressure stall data.").into();
    }
    let mut cells = Vec::with_capacity(23);
    for (column, name) in WINDOWS.iter().enumerate() {
        cells.push(KeyedView::new(
            *name,
            caption(name)
                .grid_column(column as i32 + 1)
                .horizontal_alignment(HorizontalAlignment::Right),
        ));
    }
    for (row, (name, reading)) in METRICS.into_iter().zip(readings(pressure)).enumerate() {
        let row = row as i32 + 1;
        cells.push(KeyedView::new(name, caption(name).grid_row(row)));
        for (column, window) in WINDOWS.iter().enumerate() {
            let value = percent(reading.map(|sample| sample[column]));
            let label = if reading.is_some() {
                format!("{name} · {window} · {value}")
            } else {
                format!("{name} · {window} · unavailable")
            };
            cells.push(KeyedView::new(
                format!("{name} {window}"),
                caption(&value)
                    .automation_name(label)
                    .grid_row(row)
                    .grid_column(column as i32 + 1)
                    .horizontal_alignment(HorizontalAlignment::Right),
            ));
        }
    }
    StackPanel::new().spacing(5.0).children((
        Grid::new()
            .columns([GridLength::STAR, GridLength::Auto])
            .column_spacing(4.0)
            .children((
                caption(legend),
                Grid::new().grid_column(1).children((review,)),
            )),
        Grid::new()
            .columns([
                GridLength::Star(1.35),
                GridLength::STAR,
                GridLength::STAR,
                GridLength::STAR,
            ])
            .rows([GridLength::Auto; 6])
            .column_spacing(5.0)
            .row_spacing(4.0)
            .keyed_children(cells),
    ))
}

fn percent(value: Option<f64>) -> String {
    value.map_or_else(|| "—".into(), |value| format!("{value:.2}%"))
}
