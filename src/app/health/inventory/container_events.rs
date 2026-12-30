use super::*;
use chrono::Local;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Query {
    Recent(ContainerEventsWindow),
    Historical(LogRange),
}

pub(super) struct History {
    visit: Arc<()>,
    inspection_range: Option<LogRange>,
    pub requested: bool,
    pub query: Query,
    snapshot: Option<(Query, Vec<ContainerEvent>)>,
    choice: Choice,
    error: Option<String>,
}

impl History {
    pub fn for_inspection(comparison: Option<(LogRange, bool)>) -> Self {
        let query = match comparison {
            Some((range, true)) => Query::Historical(range),
            _ => Query::Recent(ContainerEventsWindow::default()),
        };
        Self {
            visit: Arc::new(()),
            inspection_range: comparison.map(|(range, _)| range),
            requested: true,
            query,
            snapshot: None,
            choice: Choice::default(),
            error: None,
        }
    }

    pub fn historical(range: LogRange) -> Self {
        Self {
            query: Query::Historical(range),
            ..Self::for_inspection(None)
        }
    }

    // Saved recordings have a fixed range and return to the recording. The
    // same query from a live comparison must return to container details.
    pub fn is_recording(&self) -> bool {
        self.inspection_range.is_none() && matches!(self.query, Query::Historical(_))
    }

    pub fn select(&mut self, visit: &Arc<()>, query: Query) {
        if Arc::ptr_eq(&self.visit, visit)
            && !self.is_recording()
            && self.query != query
            && !matches!(query, Query::Historical(range) if Some(range) != self.inspection_range)
        {
            self.query = query;
            self.requested = true;
        }
    }

    pub fn finish(&mut self, query: Query, result: Result<Vec<ContainerEvent>, String>) {
        match result {
            Ok(events) => {
                let choices = events
                    .iter()
                    .enumerate()
                    .filter_map(|(i, event)| {
                        let at = LogEvent::new(event.time?)?;
                        let label = format!(
                            "{} · {} · {}",
                            i + 1,
                            event.description(),
                            at.at.with_timezone(&Local).format("%H:%M:%S")
                        );
                        Some((label, Some(at)))
                    })
                    .collect();
                self.choice = Choice { choices, index: 0 };
                self.snapshot = Some((query, events));
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn current(&self) -> bool {
        !self.requested
            && self.error.is_none()
            && self
                .snapshot
                .as_ref()
                .is_some_and(|(query, _)| *query == self.query)
    }

    pub fn choose(&mut self, choice: &Choice) {
        if self.current() {
            self.choice.select(choice);
        }
    }

    pub fn selected_event(&self, choice: &Choice) -> Option<LogEvent> {
        self.current().then_some(())?;
        self.choice.event(choice)
    }

    pub fn fields(
        &self,
        pending: bool,
        allow_logs: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> Vec<KeyedView> {
        let loading = self.requested || pending;
        let visit = self.visit.clone();
        let mut fields = Vec::new();
        if !self.is_recording() {
            let options = ContainerEventsWindow::OPTIONS
                .map(|w| (Query::Recent(w), w.label()))
                .into_iter()
                .chain(
                    self.inspection_range
                        .map(|range| (Query::Historical(range), "Between inspections")),
                );
            fields.push(window_field(
                "Container event window",
                self.query,
                options,
                loading,
                move |window| Action::ContainerEventsWindow(visit.clone(), window),
                ctx,
            ));
        }
        if let Query::Historical(range) = self.query {
            fields.push(KeyedView::new(
                "events-range",
                history::range_caption(range),
            ));
        }
        if loading {
            fields.push(KeyedView::new(
                "events-loading",
                caption("Reading Docker events…"),
            ));
        }
        if let Some(error) = &self.error {
            let error = triage::display_output(error);
            let text = if self.snapshot.is_some() {
                format!("Previous result · {error}")
            } else {
                error
            };
            fields.push(KeyedView::new("events-error", caption(&text)));
        }
        let Some((query, events)) = &self.snapshot else {
            return fields;
        };
        let mut summary = if events.is_empty() {
            "No retained events".to_owned()
        } else {
            format!("{} retained events", events.len())
        };
        match query {
            Query::Recent(window) => {
                summary.push_str(" · ");
                summary.push_str(window.label());
            }
            Query::Historical(range) if *query != self.query => {
                summary.push_str(" · ");
                summary.push_str(&history::range_label(*range));
            }
            Query::Historical(_) => {}
        }
        fields.push(KeyedView::new("events-summary", caption(&summary)));
        if allow_logs && !pending && self.current() && !self.choice.choices.is_empty() {
            fields.push(KeyedView::new(
                "event-logs",
                self.choice.picker(Picker::Event, ctx),
            ));
        }
        if !events.is_empty() {
            fields.push(KeyedView::new(
                "event-document",
                crate::app::log_text::view(
                    "Docker event history",
                    "docker-container-events",
                    0,
                    events.iter().map(event_line),
                    None,
                )
                .text_wrapping(TextWrapping::Wrap),
            ));
        }
        fields
    }
}

// A refresh can put a different event at exactly the same row, even if
// both have the same label. Keep the menu tied to the displayed snapshot.
#[derive(Clone, Default)]
pub struct Choice {
    pub(super) choices: Arc<[(String, Option<LogEvent>)]>,
    pub(super) index: usize,
}

impl Choice {
    pub(super) fn select(&mut self, choice: &Self) {
        if Arc::ptr_eq(&choice.choices, &self.choices) && choice.index < self.choices.len() {
            self.index = choice.index;
        }
    }

    pub(super) fn event(&self, choice: &Self) -> Option<LogEvent> {
        if self.index != choice.index || !Arc::ptr_eq(&choice.choices, &self.choices) {
            return None;
        }
        self.selected_event()
    }

    fn selected_event(&self) -> Option<LogEvent> {
        self.choices.get(self.index)?.1
    }

    pub(super) fn picker(&self, kind: Picker, ctx: &ViewContext<TerminalApp>) -> View {
        View::component::<EventTools>(Input {
            choice: self.clone(),
            kind,
            sender: ctx.sender(),
        })
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Picker {
    Event,
    Health { loading: bool, allow_logs: bool },
}

#[derive(Clone)]
struct Input {
    choice: Choice,
    kind: Picker,
    sender: LocalSender<Message>,
}

impl PartialEq for Input {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.choice.choices, &other.choice.choices)
            && self.choice.index == other.choice.index
            && self.kind == other.kind
    }
}

struct EventTools;

impl Component for EventTools {
    type Input = Input;
    type Message = ();

    fn create(_: &Input, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &Input, _: &mut ViewContext<Self>) -> View {
        let choice = input.choice.clone();
        let choices = choice.choices.clone();
        let kind = input.kind;
        let (name, label, loading, allow_logs) = match kind {
            Picker::Event => (
                "Docker event for logs",
                "Logs around selected event",
                false,
                true,
            ),
            Picker::Health {
                loading,
                allow_logs,
            } => (
                "Health check run",
                "Logs around selected health check",
                loading,
                allow_logs,
            ),
        };
        let picker = ComboBox::new()
            .automation_name(name)
            .is_enabled(!loading)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .items_source(choices.iter().map(|(name, _)| name.clone()))
            .selected_index(Some(choice.index))
            .on_selection_changed(input.sender.callback(move |index: Option<usize>| {
                index.map_or(Message::ControlIdle, |index| {
                    let choice = Choice {
                        choices: choices.clone(),
                        index,
                    };
                    message(match kind {
                        Picker::Event => Action::ChooseContainerEvent(choice),
                        Picker::Health { .. } => Action::SelectContainerHealthCheck(choice),
                    })
                })
            }));
        if loading || !allow_logs || choice.selected_event().is_none() {
            return picker.into();
        }
        Grid::new()
            .columns([GridLength::STAR, GridLength::Auto])
            .column_spacing(4.0)
            .children((
                picker,
                log_button(
                    title_tools::button(label).grid_column(1),
                    true,
                    &input.sender,
                    move |scope| Action::OpenContainerEventLog(choice.clone(), scope),
                ),
            ))
    }
}

pub(super) fn log_button(
    button: Button,
    container: bool,
    sender: &LocalSender<Message>,
    open: impl Fn(Option<HostJournal>) -> Action + 'static,
) -> View {
    const LOGS: &str = "Container logs";
    let items = container
        .then(|| MenuItem::item("container", LOGS))
        .into_iter()
        .chain([
            MenuItem::item("system", SYSTEM_JOURNAL),
            MenuItem::item("kernel", KERNEL_JOURNAL),
        ]);
    button
        .content(FontIcon::new().glyph("\u{e823}"))
        .tooltip_with(title_tools::below(
            "Open five minutes of logs around this Docker event",
        ))
        .menu(Menu::new(
            items,
            sender.callback(move |label: String| {
                let scope = match label.as_str() {
                    LOGS if container => None,
                    SYSTEM_JOURNAL => Some(HostJournal::System),
                    KERNEL_JOURNAL => Some(HostJournal::Kernel),
                    _ => return Message::ControlIdle,
                };
                message(open(scope))
            }),
        ))
}

pub(super) fn window_field<T: Copy + PartialEq + 'static>(
    label: &str,
    selected: T,
    options: impl IntoIterator<Item = (T, &'static str)>,
    loading: bool,
    action: impl Fn(T) -> Action + 'static,
    ctx: &ViewContext<TerminalApp>,
) -> KeyedView {
    let (windows, labels): (Vec<_>, Vec<_>) = options.into_iter().unzip();
    KeyedView::new(
        "events-window",
        ComboBox::new()
            .automation_name(label)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .is_enabled(!loading)
            .items_source(labels)
            .selected_index(windows.iter().position(|&window| window == selected))
            .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                index
                    .and_then(|index| windows.get(index).copied())
                    .map_or(Message::ControlIdle, |window| message(action(window)))
            })),
    )
}

pub(super) fn event_line(event: &ContainerEvent) -> String {
    let time = event.time.map_or_else(
        || "Time unavailable".into(),
        |time| {
            time.with_timezone(&Local)
                .format("%Y-%m-%d %H:%M:%S%.f %:z")
                .to_string()
        },
    );
    format!("{time} · {}", event.description())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_choices_require_the_displayed_snapshot_selection_and_a_usable_time() {
        let mut history = History::for_inspection(None);
        history.requested = false;
        let event = |time| ContainerEvent {
            time,
            action: "die".into(),
            exit_code: Some(137),
            signal: None,
        };
        let at = chrono::DateTime::from_timestamp(1_782_864_300, 123_456_789).unwrap();
        let earlier = at - chrono::TimeDelta::nanoseconds(1);
        let events = || vec![event(None), event(Some(at)), event(Some(earlier))];
        history.finish(history.query, Ok(events()));
        assert_eq!(history.choice.choices.len(), 2);
        let mut choice = history.choice.clone();
        let selected = history.selected_event(&choice).unwrap();
        assert_eq!(selected.at, at);
        assert_eq!(selected.range, LogRange::around_sample(at).unwrap());
        choice.index = 1;
        assert!(history.selected_event(&choice).is_none());
        history.choose(&choice);
        assert_eq!(history.selected_event(&choice).unwrap().at, earlier);
        history.requested = true;
        assert!(history.selected_event(&choice).is_none());
        history.requested = false;
        history.finish(history.query, Err("no response".into()));
        assert!(history.selected_event(&choice).is_none());
        history.finish(history.query, Ok(events()));
        history.choose(&choice);
        assert_eq!(history.choice.index, 0);
        choice.index = 0;
        assert!(history.selected_event(&choice).is_none());
        history.finish(history.query, Ok(vec![event(None)]));
        assert!(history.choice.choices.is_empty());
    }

    #[test]
    fn a_live_window_stays_switchable_while_a_saved_recording_stays_fixed() {
        let range = LogRange::around_sample(chrono::Utc::now()).unwrap();
        let fixed = Query::Historical(range);
        let hour = Query::Recent(ContainerEventsWindow::Hour);
        let mut pinned = History::for_inspection(Some((range, true)));
        assert_eq!(pinned.query, fixed);
        assert!(!pinned.is_recording());
        let mut rolling = History::for_inspection(Some((range, false)));
        assert_eq!(rolling.query, hour);
        for history in [&mut pinned, &mut rolling] {
            let visit = history.visit.clone();
            let initial = history.query;
            history.requested = false;
            history.select(&visit, initial);
            history.select(&Arc::new(()), Query::Recent(ContainerEventsWindow::Day));
            history.select(&visit, Query::Historical(range.next_window().unwrap()));
            assert!(!history.requested);
            history.select(&visit, hour);
            assert_eq!(history.query, hour);
            history.select(&visit, fixed);
            assert_eq!(history.query, fixed);
            assert!(history.requested);
            assert!(!history.is_recording());
        }
        let mut saved = History::historical(range);
        saved.requested = false;
        saved.select(&saved.visit.clone(), hour);
        assert!(saved.is_recording());
        assert_eq!(saved.query, fixed);
        assert!(!saved.requested);
        let mut first = History::for_inspection(None);
        first.select(&first.visit.clone(), fixed);
        assert_eq!(first.query, hour);
    }
}
