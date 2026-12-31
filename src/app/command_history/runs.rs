//! Command timings through one selected capture, independent of list filters.
use super::*;
use w11term::command_timing::RunChoice;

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

pub(in crate::app) fn running_baseline_label(stats: RunBaseline, elapsed_ms: u64) -> String {
    let mut label = format!(
        "Earlier successes   Median {} · {} timed",
        half_ms(stats.twice_median_ms),
        stats.count
    );
    // Before completion, a shorter elapsed time is not evidence of a speedup.
    let delta = stats.twice_delta_ms(elapsed_ms);
    if delta > 0 {
        label.push_str(&format!(" · {} over median", half_ms(delta.unsigned_abs())));
    }
    label
}

pub(super) fn delta_label(ms: i128) -> String {
    match ms.cmp(&0) {
        std::cmp::Ordering::Greater => format!("{} slower", half_ms(ms.unsigned_abs())),
        std::cmp::Ordering::Less => format!("{} faster", half_ms(ms.unsigned_abs())),
        std::cmp::Ordering::Equal => "At the median".into(),
    }
}

pub(super) fn baseline(baseline: Option<RunBaseline>, selected: Option<u64>) -> String {
    let Some(baseline) = baseline else {
        return "Earlier successful runs · No timed samples".into();
    };
    let change = selected.map_or_else(
        || "Duration unavailable".into(),
        |ms| delta_label(baseline.twice_delta_ms(ms)),
    );
    format!(
        "Earlier successful runs · Median {} · {} timed · Selected · {change}",
        half_ms(baseline.twice_median_ms),
        baseline.count
    )
}

pub(super) fn timings_tsv(frame: &Snapshot, selected: CommandLink) -> Option<String> {
    use std::fmt::Write;

    let mut runs = frame.command_runs(selected).peekable();
    runs.peek()?;
    // Only cells derived from numbers or fixed labels belong in the table.
    // Command text, paths and output can contain tabs, newlines or formulas.
    let mut table =
        String::from("Capture\tFinished (local)\tExit code\tElapsed (ms)\tOutput available\r\n");
    for entry in runs {
        let finished =
            format_local_time(entry.timing.finished_unix_ms, "%Y-%m-%d %H:%M:%S%.3f %:z")
                .unwrap_or_default();
        let exit = entry.exit_code.map(|n| n.to_string()).unwrap_or_default();
        let elapsed = entry
            .timing
            .duration_ms
            .map(|n| n.to_string())
            .unwrap_or_default();
        let available = if entry.output.is_ok() { "Yes" } else { "No" };
        write!(
            table,
            "{}\t{finished}\t{exit}\t{elapsed}\t{available}\r\n",
            entry.id
        )
        .expect("writing to a String");
    }
    Some(table)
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

// Keep the flyout stable across unrelated repaints. It records only the
// capture IDs offered on this visit, never the command or output.
#[derive(Clone)]
struct RunMenu {
    pane: u64,
    visit: Arc<CommandLink>,
    choices: [(String, u64, bool); 3],
    sender: LocalSender<Message>,
}

impl PartialEq for RunMenu {
    fn eq(&self, other: &Self) -> bool {
        self.pane == other.pane
            && Arc::ptr_eq(&self.visit, &other.visit)
            && self.choices == other.choices
    }
}

struct RunButton;

impl Component for RunButton {
    type Input = RunMenu;
    type Message = ();

    fn create(_: &Self::Input, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &Self::Input, _: &mut ViewContext<Self>) -> View {
        let RunMenu {
            pane,
            visit,
            choices,
            sender,
        } = input.clone();
        let compare = move |id| {
            Message::History(Action::InPane(
                pane,
                HistoryAction::Compare(CompareRequest::CompareRun(visit.clone(), id)),
            ))
        };
        let button = Button::new().automation_name("Compare with a successful run");
        let (_, id, readable) = choices[0];
        if choices.iter().all(|choice| choice.1 == id) {
            return button
                .is_enabled(readable)
                .on_click(sender.callback(move |_| compare(id)))
                .content(format!("Compare with capture {id}"));
        }
        let items = choices
            .iter()
            .map(|(label, _, readable)| {
                if *readable {
                    MenuItem::item(label.clone(), label.clone())
                } else {
                    MenuItem::disabled(label.clone(), label.clone())
                }
            })
            .collect::<Vec<_>>();
        button.content("Compare with…").menu(Menu::new(
            items,
            sender.callback(move |label: String| {
                let Some((_, id, true)) = choices.iter().find(|(name, _, _)| *name == label) else {
                    return Message::ControlIdle;
                };
                compare(*id)
            }),
        ))
    }
}

pub(super) fn view(
    app: &TerminalApp,
    pane: u64,
    token: &Arc<CommandLink>,
    feedback: &str,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let back = token.clone();
    let copy = token.clone();
    let frame = app.review_history_frame(pane);
    let runs: Vec<_> = frame
        .iter()
        .flat_map(|frame| frame.command_runs(**token))
        .collect();
    let request =
        move |request| Message::History(Action::InPane(pane, HistoryAction::Compare(request)));
    let header = Grid::new()
        .columns([
            GridLength::Auto,
            GridLength::STAR,
            GridLength::Auto,
            GridLength::Auto,
        ])
        .column_spacing(8.)
        .children((
            TextBlock::new().font_size(24.).text("Run history"),
            TextBlock::new()
                .grid_column(1)
                .text(feedback)
                .text_wrapping(TextWrapping::Wrap)
                .vertical_alignment(VerticalAlignment::Center),
            Border::new()
                .grid_column(2)
                .content(title_tools::toolbar_button(
                    "Copy run timings as TSV",
                    "\u{e8c8}",
                    !runs.is_empty(),
                    ctx.callback(move |_| request(CompareRequest::CopyRuns(copy.clone()))),
                )),
            Button::new()
                .grid_column(3)
                .on_click(ctx.callback(move |_| request(CompareRequest::CloseRuns(back.clone()))))
                .content("Back to command history"),
        ));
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
    let summary: View = if let Some(stats) = stats.filter(|_| current.output.is_ok()) {
        let choices = [
            ("Closest to median", RunChoice::NearestMedian),
            ("Fastest", RunChoice::Fastest),
            ("Slowest", RunChoice::Slowest),
        ]
        .map(|(label, choice)| {
            let id = stats.capture_id(choice);
            let readable = runs
                .iter()
                .any(|entry| entry.id == id && entry.output.is_ok());
            let suffix = if readable { "" } else { " · No output" };
            (format!("{label} · Capture {id}{suffix}"), id, readable)
        });
        Grid::new()
            .columns([GridLength::STAR, GridLength::Auto])
            .column_spacing(8.)
            .children((
                line(summary).vertical_alignment(VerticalAlignment::Center),
                Border::new()
                    .grid_column(1)
                    .content(View::component::<RunButton>(RunMenu {
                        pane,
                        visit: token.clone(),
                        choices,
                        sender: ctx.sender(),
                    })),
            ))
    } else {
        line(summary).into()
    };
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
                    summary,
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
    fn command_run_table_keeps_zeroes_and_omits_missing_or_private_fields() {
        let (tx, _) = tokio::sync::mpsc::unbounded_channel();
        let terminal = w11term::terminal::create(TerminalSize::default(), tx);
        let mut frame = Snapshot::capture(&terminal, None, 1, 0, String::new(), 0);
        let make = |id, exit_code, elapsed| {
            let mut entry = CompletedCommand {
                id,
                start_token: None,
                finished_at: std::time::Instant::now(),
                timing: Default::default(),
                command: Some("=private\tcommand".into()),
                reported_directory: Some(Arc::from("file://host/private")),
                output: if id == 1 {
                    Err("lost")
                } else {
                    Ok("private output".into())
                },
                exit_code,
            };
            entry.timing.finished_unix_ms = u64::MAX;
            entry.timing.duration_ms = elapsed;
            Arc::new(entry)
        };
        frame.command_history = Arc::new(
            [
                make(1, None, None),
                make(2, Some(0), Some(0)),
                make(3, Some(1), Some(11)),
            ]
            .into(),
        );
        let link = CommandLink {
            generation: frame.connection_generation,
            id: 2,
        };
        let table = timings_tsv(&frame, link).unwrap();
        assert_eq!(
            table,
            "Capture\tFinished (local)\tExit code\tElapsed (ms)\tOutput available\r\n1\t\t\t\tNo\r\n2\t\t0\t0\tYes\r\n"
        );
        assert!(
            timings_tsv(
                &frame,
                CommandLink {
                    generation: link.generation + 1,
                    ..link
                }
            )
            .is_none()
        );
        assert!(timings_tsv(&frame, CommandLink { id: 4, ..link }).is_none());
    }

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
