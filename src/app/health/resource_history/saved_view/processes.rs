//! Local-only tables for the selected column in Recent SSH Health history.
use super::*;

mod compare;

pub(super) fn view(window: &Window, inspection: Inspection) -> View {
    if let Some(baseline) = inspection.baseline {
        return compare::view(
            window,
            baseline,
            inspection.selected,
            inspection.changes_only,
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
        "CPU and RAM can peak at different times. These local readings stay out of saved histories and analysis."
    };
    StackPanel::new().spacing(6.0).children((
        caption(&format!("Selected interval · {title}")),
        caption(note),
        table(peaks.cpu.as_ref(), true),
        table(peaks.memory.as_ref(), false),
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

fn table(ranking: Option<&process_peaks::Ranking>, cpu: bool) -> View {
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
                ranking_row(&row.pid.to_string(), &row.name, &row.value(cpu), false),
            )
        })),
    )
}
