//! Read-only drilldown from a logical CPU to host activity at the same clock second.
use super::*;
use std::sync::OnceLock;

pub(super) type Tasks = OnceLock<Result<processes::AtSecond, &'static str>>;

impl Selection {
    pub(in crate::app::triage::source) fn matching_processes(
        &self,
        report: &TriageReport,
        index: usize,
        local_clock: Option<&str>,
        ctx: &ViewContext<TerminalApp>,
    ) -> Option<KeyedView> {
        self.active_metric()?;
        let cursor = self.cursor.as_ref()?;
        if report.collection.samples.get(index)?.id != "mpstat" {
            return None;
        }
        let title = "Processes at this second";
        let mut header = title.to_string();
        let mut fields = Vec::new();
        if let Some(tasks) = &cursor.tasks {
            match tasks.get_or_init(|| processes::at_cpu_reading(report, index, cursor.line())) {
                Err(reason) => fields.push(detail("unavailable", *reason)),
                Ok(tasks) => {
                    header = match local_clock {
                        Some(time) => format!("Processes at {time} · pidstat"),
                        None => format!("Processes at {} UTC · pidstat", tasks.clock),
                    };
                    if !tasks.complete {
                        fields.push(detail(
                            "incomplete",
                            "Incomplete pidstat output. Some processes may be missing.",
                        ));
                    }
                    if tasks.rows.is_empty() {
                        fields.push(detail(
                            "idle",
                            "No recorded process used more than 0% CPU at this second.",
                        ));
                    } else {
                        fields.push(detail("scope", "Up to five busiest processes across all CPUs. The clocks agree to one second. Tasks can move between cores."));
                        fields.push(KeyedView::new(
                            "columns",
                            health::ranking_row("PID", "Name", "CPU", true),
                        ));
                    }
                    for task in &tasks.rows {
                        let (_, line) = task.evidence();
                        let pid = task.pid.to_string();
                        let command = display_output(&task.command);
                        let value = task.value();
                        let request = cursor.request(Command::InspectTask(line));
                        fields.push(KeyedView::new(
                            line,
                            health::process_button(
                                health::ranking_row(&pid, &command, &value, false),
                                format!("Inspect {command} · PID {pid} · {value} CPU · pidstat line {line}"),
                                true,
                                ctx.callback(move |_| message(Action::ReadingAction(request.clone()))),
                            ),
                        ));
                    }
                }
            }
        }
        let request = cursor.request(Command::ShowTasks(true));
        Some(KeyedView::new(
            "matching-processes",
            Expander::new()
                .automation_name(title)
                .horizontal_alignment(HorizontalAlignment::Stretch)
                .is_expanded(cursor.tasks.is_some())
                .on_is_expanded_changed(ctx.callback(move |show| {
                    message(Action::ReadingAction(ReadingAction {
                        command: Command::ShowTasks(show),
                        ..request.clone()
                    }))
                }))
                .slots([
                    SlotView::new(ExpanderSlot::Header, TextBlock::new().text(header)),
                    SlotView::new(
                        ExpanderSlot::Content,
                        StackPanel::new().spacing(2.0).keyed_children(fields),
                    ),
                ]),
        ))
    }
}

impl Panel {
    pub(super) fn inspect_task(&mut self, report: &TriageReport, sample: usize, line: usize) {
        let Some(tasks) = self
            .source
            .as_ref()
            .and_then(|s| s.cursor.as_ref())
            .and_then(|c| c.tasks.as_ref())
            .and_then(Tasks::get)
            .and_then(|r| r.as_ref().ok())
        else {
            return;
        };
        let Some(task) = tasks
            .rows
            .iter()
            .find(|t| t.evidence() == ("pidstat", line))
        else {
            return;
        };
        let index = tasks.sample;
        let history = task.history(report, index);
        let Some(origin) = self.source.take() else {
            return;
        };
        self.select_sample(index, Some(Focus::Stdout(line)));
        if let Some(selection) = &mut self.source {
            selection.mark_reading(Some(TriageMetric::ProcessCpu));
            selection.cursor = history.map(|h| Box::new(Cursor::process(h)));
            selection.cpu_origin = Some(Box::new((sample, origin)));
        }
    }

    pub(in crate::app::triage) fn restore_cpu_reading(&mut self) -> bool {
        let Some(origin) = self.source.as_mut().and_then(|s| s.cpu_origin.take()) else {
            return false;
        };
        let (index, source) = *origin;
        self.select_sample(index, None);
        source.reveal(&mut self.output_pages);
        self.source = Some(source);
        true
    }
}
