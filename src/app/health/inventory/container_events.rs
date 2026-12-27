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
                self.snapshot = Some((query, events));
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
    }

    pub fn fields(&self, pending: bool, ctx: &ViewContext<TerminalApp>) -> Vec<KeyedView> {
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
