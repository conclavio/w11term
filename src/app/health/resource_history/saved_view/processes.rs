//! The local tables retain names and PIDs. Reviews see only optional aliases and readings.
use super::*;
use process_peaks::{Peaks, Ranking};

mod citation;
mod compare;
mod review;
mod search;
mod trace;
use review::Aliases;
pub(super) use review::{append_review, available, review_option};
pub(super) use search::Search;
pub use search::SearchAction;
use trace::Controls;
pub use trace::TraceAction;

fn endpoints(window: &Window, inspection: Inspection) -> [Option<&Peaks>; 2] {
    [inspection.baseline, Some(inspection.selected)]
        .map(|index| Some(&window.intervals().nth(index?)?.1?.processes))
}

fn samples(peaks: [Option<&Peaks>; 2], cpu: bool) -> [Option<&Ranking>; 2] {
    peaks.map(|slot| {
        if cpu {
            slot?.cpu.as_ref()
        } else {
            slot?.memory.as_ref()
        }
    })
}

pub(super) fn view(
    loaded: &Loaded,
    inspection: Inspection,
    visit: &Arc<()>,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let search = &loaded.process_search;
    let body = if search.active() {
        search.results(visit, ctx)
    } else {
        rankings_view(loaded, inspection, visit, ctx)
    };
    if !search::available(loaded) {
        return body;
    }
    StackPanel::new()
        .spacing(5.)
        .children((search.field(visit, ctx), body))
}

fn rankings_view(
    loaded: &Loaded,
    inspection: Inspection,
    visit: &Arc<()>,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let controls = Controls::new(loaded, inspection, visit, ctx);
    let rankings = tables(loaded, inspection, &controls);
    if let Some(identity) = loaded.tracked_process {
        StackPanel::new()
            .spacing(8.)
            .children((controls.panel(&loaded.doc.window, identity), rankings))
    } else {
        rankings
    }
}

fn tables(loaded: &Loaded, inspection: Inspection, controls: &Controls<'_>) -> View {
    let window = &loaded.doc.window;
    let aliases = if loaded.interval_review(inspection).processes {
        Aliases::new(window)
    } else {
        Aliases::default()
    };
    if inspection.baseline.is_some() {
        return compare::view(
            endpoints(window, inspection),
            inspection.changes_only,
            &aliases,
            controls,
        );
    }
    let Some((age, Some(slot))) = window.intervals().nth(inspection.selected) else {
        return caption("No readings were recorded in this interval.").into();
    };
    let peaks = &slot.processes;
    let title = if age == 0 {
        "Latest".into()
    } else {
        format!("{age} s before latest")
    };
    let note = if peaks.cpu.is_none() && peaks.memory.is_none() {
        "No rankings at these peaks. Expand CPU or Memory in live Health to collect process samples. CPU needs two readings."
    } else {
        "CPU and RAM can peak at different times. Process names and PIDs stay on this PC."
    };
    StackPanel::new().spacing(6.0).children((
        caption(&format!("Selected interval · {title}")),
        caption(note),
        table(peaks.cpu.as_ref(), true, &aliases, controls),
        table(peaks.memory.as_ref(), false, &aliases, controls),
    ))
}

fn stamp(ranking: &process_peaks::Ranking) -> String {
    let time = ranking
        .at
        .with_timezone(&chrono::Local)
        .format("%Y-%m-%d %H:%M:%S%.3f %:z")
        .to_string();
    let coverage = if ranking.partial {
        " · Partial sample"
    } else {
        ""
    };
    format!("{time}{coverage}")
}

fn table(ranking: Option<&Ranking>, cpu: bool, aliases: &Aliases, controls: &Controls<'_>) -> View {
    let label = if cpu { "CPU" } else { "RAM" };
    let Some(ranking) = ranking else {
        return caption(&format!("No process ranking at the {label} peak")).into();
    };
    let title = format!("{label} peak · {}%", ranking.percent);
    let hint = if cpu {
        "100% is one logical CPU"
    } else {
        "Resident memory includes shared pages"
    };
    let empty = if cpu {
        "No CPU activity in sampled processes"
    } else {
        "No resident memory reported"
    };
    StackPanel::new().spacing(3.0).keyed_children(
        [
            KeyedView::new("heading", TextBlock::new().text(title)),
            KeyedView::new("time", caption(&stamp(ranking))),
            KeyedView::new("hint", caption(hint)),
            KeyedView::new(
                "columns",
                if ranking.rows.is_empty() {
                    caption(empty).into()
                } else {
                    ranking_row("PID", "Name", if cpu { "CPU %" } else { "RSS" }, true)
                },
            ),
        ]
        .into_iter()
        .chain(ranking.rows.iter().map(|row| {
            KeyedView::new(
                format!("peak-{}-{}", row.pid, row.started),
                controls.row(
                    cpu,
                    row,
                    ranking_row(
                        &row.pid.to_string(),
                        &aliases.local(row.pid, row.started, &row.name),
                        &row.value(cpu),
                        false,
                    ),
                ),
            )
        })),
    )
}
