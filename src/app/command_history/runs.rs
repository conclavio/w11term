//! Command timings through one selected capture, independent of list filters.
use super::*;
use w11term::command_timing::RunBaseline;

impl HistoryPage {
    pub(super) fn current_runs(&self, token: &Arc<CommandLink>) -> bool {
        self.comparison.is_none()
            && self
                .runs
                .as_ref()
                .is_some_and(|active| Arc::ptr_eq(active, token))
            && self.selected == Some((token.generation, token.id))
    }
}

// Two integral middle samples can have a half-millisecond median. Keep the
// exact midpoint and delta without rounding or adding two u64s together.
fn half_ms(twice: u128) -> String {
    if twice == 0 {
        return "0 ms".into();
    }
    let fraction = if twice % 2 == 1 { ".5" } else { "" };
    format!("{}{fraction} ms", twice / 2)
}

fn baseline(baseline: Option<RunBaseline>, selected: Option<u64>) -> String {
    let Some(baseline) = baseline else {
        return "Earlier successful runs · No timed samples".into();
    };
    let change = match selected.map(|ms| baseline.twice_delta_ms(ms)) {
        Some(ms) if ms > 0 => format!("{} slower", half_ms(ms.unsigned_abs())),
        Some(ms) if ms < 0 => format!("{} faster", half_ms(ms.unsigned_abs())),
        Some(_) => "At the median".into(),
        None => "Duration unavailable".into(),
    };
    format!(
        "Earlier successful runs · Median {} · {} timed · Selected · {change}",
        half_ms(baseline.twice_median_ms),
        baseline.count
    )
}

fn columns([id, finished, status, elapsed, action]: [String; 5]) -> View {
    let cell = |text, column| {
        TextBlock::new()
            .text(text)
            .grid_column(column)
            .vertical_alignment(VerticalAlignment::Center)
            .text_wrapping(TextWrapping::Wrap)
    };
    Grid::new()
        .column_spacing(12.)
        .columns([
            GridLength::Pixel(80.),
            GridLength::Star(2.5),
            GridLength::Star(1.2),
            GridLength::Star(1.2),
            GridLength::Star(1.3),
        ])
        .children((
            cell(id, 0),
            cell(finished, 1),
            cell(status, 2),
            cell(elapsed, 3),
            cell(action, 4),
        ))
}

pub(super) fn view(
    app: &TerminalApp,
    pane: u64,
    token: &Arc<CommandLink>,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let back = token.clone();
    let request =
        move |request| Message::History(Action::InPane(pane, HistoryAction::Compare(request)));
    let header = Grid::new()
        .columns([GridLength::STAR, GridLength::Auto])
        .children((
            TextBlock::new().font_size(24.).text("Run history"),
            Button::new()
                .grid_column(1)
                .on_click(ctx.callback(move |_| request(CompareRequest::CloseRuns(back.clone()))))
                .content("Back to command history"),
        ));
    let frame = app.review_history_frame(pane);
    let runs: Vec<_> = frame
        .iter()
        .flat_map(|frame| frame.command_runs(**token))
        .collect();
    let line = |text: String| {
        TextBlock::new()
            .text(text)
            .text_wrapping(TextWrapping::Wrap)
    };
    let Some(current) = runs.last() else {
        return StackPanel::new().margin(16.).spacing(10.).children((
            header,
            line("This capture is no longer available in the original connection.".into()),
        ));
    };
    let points: Vec<_> = runs.iter().map(|entry| entry.timing.duration_ms).collect();
    let peak = points.iter().flatten().copied().max().unwrap_or(0);
    let chart = crate::app::health::history_chart("Elapsed", &points, peak, 24., elapsed_label)
        .unwrap_or_else(|| line("No durations recorded.".into()).into());
    let stats = frame
        .as_ref()
        .and_then(|frame| frame.command_run_baseline(**token));
    let summary = baseline(stats, current.timing.duration_ms);
    let count = if runs.len() == 1 {
        "1 retained run".into()
    } else {
        format!("{} retained runs", runs.len())
    };
    let rows = runs.iter().map(|entry| {
        let id = entry.id;
        let selected = id == current.id;
        let can_compare = !selected && current.output.is_ok() && entry.output.is_ok();
        let state = match (selected, can_compare, entry.output.is_ok()) {
            (true, _, false) => "Selected · No output",
            (true, _, _) => "Selected",
            (_, true, _) => "Compare",
            (_, _, false) => "No output",
            _ => "Unavailable",
        };
        let status = command_status(entry);
        let finished =
            timestamp_label(entry.timing.finished_unix_ms).unwrap_or_else(|| "Unknown".into());
        let elapsed = entry
            .timing
            .duration_ms
            .map_or_else(|| "Unavailable".into(), elapsed_label);
        let row = columns([id.to_string(), finished, status, elapsed, state.into()]);
        let view = if can_compare {
            let target = token.clone();
            Button::new()
                .style(ButtonStyle::Subtle)
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .horizontal_content_alignment(HorizontalAlignment::Stretch)
                .padding(8.)
                .automation_name(format!("Compare capture {id} with capture {}", current.id))
                .on_click(
                    ctx.callback(move |_| request(CompareRequest::CompareRun(target.clone(), id))),
                )
                .content(row)
        } else {
            Border::new()
                .padding(8.)
                .background(Color::rgb(42, 46, 51))
                .content(row)
        };
        KeyedView::new(format!("run-{id}"), view)
    });
    Grid::new()
        .margin(16.)
        .row_spacing(10.)
        .rows([GridLength::Auto, GridLength::STAR])
        .children((
            header,
            ScrollViewer::new()
                .grid_row(1)
                .content(StackPanel::new().spacing(10.).children((
                    line(command_name(current)),
                    line(format!("{count} · Oldest to newest")),
                    chart,
                    line(summary),
                    Border::new().padding(8.).content(columns(
                        ["Capture", "Finished (local)", "Status", "Elapsed", ""].map(String::from),
                    )),
                    StackPanel::new().spacing(2.).keyed_children(rows),
                ))),
        ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_run_baseline_uses_only_timed_successes_and_keeps_midpoints() {
        let stats = RunBaseline::from_earlier(
            [
                (1, Some(0), Some(3)),
                (2, Some(2), Some(10)),
                (3, Some(0), None),
                (4, None, Some(8)),
                (5, Some(0), Some(0)),
            ]
            .into_iter(),
        );
        assert_eq!(
            baseline(stats, Some(2)),
            "Earlier successful runs · Median 1.5 ms · 2 timed · Selected · 0.5 ms slower"
        );
        assert!(baseline(stats, Some(0)).ends_with("1.5 ms faster"));
        assert!(baseline(stats, None).ends_with("Duration unavailable"));
        let rows = [u64::MAX, 7, u64::MAX].map(|value| (value, Some(0), Some(value)));
        assert!(
            baseline(RunBaseline::from_earlier(rows.into_iter()), Some(u64::MAX))
                .ends_with("At the median")
        );
        assert!(baseline(None, Some(0)).ends_with("No timed samples"));
    }
}
